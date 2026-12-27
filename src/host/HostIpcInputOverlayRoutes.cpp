// ─────────────────────────────────────────────────────────────────────────────
// HostIpcInputOverlayRoutes.cpp — 聚光灯/画图/远控/剪贴板/文本扩展/键鼠映射/窗口管理 IPC 路由
// ─────────────────────────────────────────────────────────────────────────────

#include "host/HostIpcRouter.h"

#include "clipboard/ClipboardManager.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/ContextualShortcutPolicy.h"
#include "core/hotkey/HotkeyConflictValidator.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/ipc/WindowKitController.h"
#include "core/remote/RemoteMasterEngine.h"
#include "core/utils/WinUtils.h"
#include "host/ManagedChildRegistry.h"
#include "keyboard_remapper/KeyboardRemapper.h"
#include "keyboard_remapper/MouseRemapper.h"
#include "text_expander/TextExpanderManager.h"
#include "ui/ClipboardPopupPolicy.h"
#include "ui/IClipboardPopupHost.h"
#include "ui/PasteQueueOverlay.h"
#include "ui/ScreenAnnotatorOverlay.h"
#include "ui/SlintClipboardWindow.h"
#include "ui/SpotlightOverlay.h"

#include <array>
#include <filesystem>
#include <optional>
#include <string>
#include <unordered_map>

namespace tools3000::host {

void HostIpcInputOverlayRoutes::registerSpotlightRoutes() {
    auto& mb = tools3000::core::MessageBridge::instance();

    mb.registerHostHandler("spotlight.getSettings", [](const nlohmann::json&) -> nlohmann::json {
        auto s = tools3000::ui::SpotlightOverlay::instance().getSettings();
        return {
            {"enabled", s.enabled},
            {"triggerDoubleCtrl", s.triggerDoubleCtrl},
            {"triggerHotkey", s.triggerHotkey},
            {"triggerShakeMouse", s.triggerShakeMouse},
            {"autoBypassFullscreen", s.autoBypassFullscreen},
            {"spotlightColor", s.spotlightColor},
            {"spotlightSize", s.spotlightSize},
            {"animationDurationMs", s.animationDurationMs},
            {"holdDurationMs", s.holdDurationMs},
            {"shakeThreshold", s.shakeThreshold},
            {"shakeMinDistance", s.shakeMinDistance},
            {"spotlightAnimStyle", s.spotlightAnimStyle},
            {"doubleCtrlMode", s.doubleCtrlMode},
            {"zoomLevel", s.zoomLevel},
            {"zoomFollowCursor", s.zoomFollowCursor},
            {"zoomWheelAdjust", s.zoomWheelAdjust},
            {"clickRippleEnabled", s.clickRippleEnabled},
            {"clickRippleStyle", s.clickRippleStyle},
            {"mouseTrailEnabled", s.mouseTrailEnabled},
            {"mouseTrailStyle", s.mouseTrailStyle},
            {"mouseTrailColorMode", s.mouseTrailColorMode},
            {"leftClickColor", s.leftClickColor},
            {"rightClickColor", s.rightClickColor},
            {"middleClickColor", s.middleClickColor}
        };
    });

    mb.registerHostHandler("spotlight.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
        auto s = tools3000::ui::SpotlightOverlay::instance().getSettings();
        const bool enabledProvided = params.contains("enabled") && params["enabled"].is_boolean();
        if (enabledProvided) {
            s.enabled = params["enabled"].get<bool>();
        }

        bool hotkeyChanged = false;
        std::string desiredHotkey = s.triggerHotkey;
        if (params.contains("triggerHotkey") && params["triggerHotkey"].is_string()) {
            desiredHotkey = params["triggerHotkey"].get<std::string>();
            hotkeyChanged = true;
        } else if (params.contains("triggerDoubleCtrl") && params["triggerDoubleCtrl"].is_boolean()) {
            const bool wantTrigger = params["triggerDoubleCtrl"].get<bool>();
            if (!wantTrigger) {
                desiredHotkey.clear();
                hotkeyChanged = true;
            } else if (desiredHotkey.empty()) {
                desiredHotkey = "Double+Ctrl";
                hotkeyChanged = true;
            }
        }

        if (hotkeyChanged) {
            auto& hm = tools3000::core::HotkeyManager::instance();
            if (desiredHotkey.empty()) {
                hm.clearHotkey("Toggle Spotlight");
                tools3000::core::ConfigManager::instance().set("/hotkeys/Toggle Spotlight", "");
                s.triggerHotkey.clear();
                s.triggerDoubleCtrl = false;
            } else {
                const auto parsed = tools3000::core::HotkeyDef::fromString(desiredHotkey);
                if (!parsed || !parsed->isSafe()) {
                    return {{"success", false}, {"error", "invalid hotkey"}};
                }
                const auto conflict = hm.checkConflict(*parsed, "Toggle Spotlight");
                if (conflict.hasConflict) {
                    return {
                        {"success", false},
                        {"error", conflict.conflictWith.empty()
                            ? tools3000::core::UiI18n::trUtf8("快捷键已被占用", "Shortcut is already in use")
                            : conflict.conflictWith},
                        {"conflictType", conflict.conflictType},
                        {"conflictWith", conflict.conflictWith}
                    };
                }
                if (!hm.rebindHotkey("Toggle Spotlight", *parsed)) {
                    const auto retryConflict = hm.checkConflict(*parsed, "Toggle Spotlight");
                    return {
                        {"success", false},
                        {"error", retryConflict.conflictWith.empty()
                            ? tools3000::core::UiI18n::trUtf8("快捷键已被其他程序或系统占用", "Shortcut is occupied by another app or the system")
                            : retryConflict.conflictWith},
                        {"conflictType", retryConflict.conflictType},
                        {"conflictWith", retryConflict.conflictWith}
                    };
                }
                const std::string canonical = parsed->toString();
                tools3000::core::ConfigManager::instance().set("/hotkeys/Toggle Spotlight", canonical);
                s.triggerHotkey = canonical;
                s.triggerDoubleCtrl = true;
            }
            hm.setHotkeyFeatureEnabled("Toggle Spotlight", s.enabled);
            hm.setHotkeyArmed("Toggle Spotlight", s.enabled && !s.triggerHotkey.empty());
        } else if (enabledProvided) {
            auto& hm = tools3000::core::HotkeyManager::instance();
            hm.setHotkeyFeatureEnabled("Toggle Spotlight", s.enabled);
            hm.setHotkeyArmed("Toggle Spotlight", s.enabled && !s.triggerHotkey.empty());
        }

        if (params.contains("triggerShakeMouse") && params["triggerShakeMouse"].is_boolean()) s.triggerShakeMouse = params["triggerShakeMouse"].get<bool>();
        if (params.contains("autoBypassFullscreen") && params["autoBypassFullscreen"].is_boolean()) s.autoBypassFullscreen = params["autoBypassFullscreen"].get<bool>();
        if (params.contains("spotlightColor") && params["spotlightColor"].is_string()) s.spotlightColor = params["spotlightColor"].get<std::string>();
        if (params.contains("spotlightSize") && params["spotlightSize"].is_number()) s.spotlightSize = params["spotlightSize"].get<int>();
        if (params.contains("animationDurationMs") && params["animationDurationMs"].is_number()) s.animationDurationMs = params["animationDurationMs"].get<int>();
        if (params.contains("holdDurationMs") && params["holdDurationMs"].is_number()) s.holdDurationMs = params["holdDurationMs"].get<int>();
        if (params.contains("shakeThreshold") && params["shakeThreshold"].is_number()) s.shakeThreshold = params["shakeThreshold"].get<int>();
        if (params.contains("shakeMinDistance") && params["shakeMinDistance"].is_number()) s.shakeMinDistance = params["shakeMinDistance"].get<int>();
        if (params.contains("spotlightAnimStyle") && params["spotlightAnimStyle"].is_string()) s.spotlightAnimStyle = params["spotlightAnimStyle"].get<std::string>();
        if (params.contains("doubleCtrlMode") && params["doubleCtrlMode"].is_string()) s.doubleCtrlMode = params["doubleCtrlMode"].get<std::string>();
        if (params.contains("zoomLevel") && params["zoomLevel"].is_number()) s.zoomLevel = params["zoomLevel"].get<float>();
        if (params.contains("zoomFollowCursor") && params["zoomFollowCursor"].is_boolean()) s.zoomFollowCursor = params["zoomFollowCursor"].get<bool>();
        if (params.contains("zoomWheelAdjust") && params["zoomWheelAdjust"].is_boolean()) s.zoomWheelAdjust = params["zoomWheelAdjust"].get<bool>();

        if (params.contains("clickRippleEnabled") && params["clickRippleEnabled"].is_boolean()) s.clickRippleEnabled = params["clickRippleEnabled"].get<bool>();
        if (params.contains("clickRippleStyle") && params["clickRippleStyle"].is_string()) s.clickRippleStyle = params["clickRippleStyle"].get<std::string>();
        if (params.contains("mouseTrailEnabled") && params["mouseTrailEnabled"].is_boolean()) s.mouseTrailEnabled = params["mouseTrailEnabled"].get<bool>();
        if (params.contains("mouseTrailStyle") && params["mouseTrailStyle"].is_string()) s.mouseTrailStyle = params["mouseTrailStyle"].get<std::string>();
        if (params.contains("mouseTrailColorMode") && params["mouseTrailColorMode"].is_string()) s.mouseTrailColorMode = params["mouseTrailColorMode"].get<std::string>();
        if (params.contains("leftClickColor") && params["leftClickColor"].is_string()) s.leftClickColor = params["leftClickColor"].get<std::string>();
        if (params.contains("rightClickColor") && params["rightClickColor"].is_string()) s.rightClickColor = params["rightClickColor"].get<std::string>();
        if (params.contains("middleClickColor") && params["middleClickColor"].is_string()) s.middleClickColor = params["middleClickColor"].get<std::string>();

        tools3000::ui::SpotlightOverlay::instance().updateSettings(s);
        if (enabledProvided || hotkeyChanged) {
            tools3000::core::MessageBridge::instance().pushEvent("spotlight:stateChanged", {
                {"enabled", s.enabled},
                {"triggerHotkey", s.triggerHotkey},
                {"triggerDoubleCtrl", s.triggerDoubleCtrl},
            });
            tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {
                {"name", "Toggle Spotlight"},
                {"shortcut", s.triggerHotkey},
            });
        }
        if (enabledProvided) {
            tools3000::core::MessageBridge::instance().pushEvent("plugins:changed", {{"id", "spotlight"}, {"enabled", s.enabled}});
        }
        return {
            {"success", true},
            {"triggerHotkey", s.triggerHotkey},
            {"triggerDoubleCtrl", s.triggerDoubleCtrl}
        };
    });

    mb.registerHostHandler("spotlight.trigger", [](const nlohmann::json&) -> nlohmann::json {
        tools3000::ui::SpotlightOverlay::instance().trigger();
        return {{"success", true}};
    });

    mb.registerHostHandler("spotlight.dismiss", [](const nlohmann::json&) -> nlohmann::json {
        tools3000::ui::SpotlightOverlay::instance().dismiss();
        return {{"success", true}};
    });

    mb.registerHostHandler("spotlight.resetDefaults", [](const nlohmann::json&) -> nlohmann::json {
        tools3000::ui::SpotlightOverlay::instance().resetDefaults();
        auto s = tools3000::ui::SpotlightOverlay::instance().getSettings();
        auto& hm = tools3000::core::HotkeyManager::instance();
        const auto defaultDef = tools3000::core::HotkeyDef::fromString("Double+Ctrl");
        bool boundDefault = false;
        if (defaultDef) {
            const auto conflict = hm.checkConflict(*defaultDef, "Toggle Spotlight");
            if (!conflict.hasConflict && hm.rebindHotkey("Toggle Spotlight", *defaultDef)) {
                boundDefault = true;
            }
        }
        if (boundDefault) {
            s.triggerHotkey = "Double+Ctrl";
            s.triggerDoubleCtrl = true;
        } else {
            hm.clearHotkey("Toggle Spotlight");
            s.triggerHotkey.clear();
            s.triggerDoubleCtrl = false;
        }
        tools3000::core::ConfigManager::instance().set("/hotkeys/Toggle Spotlight", s.triggerHotkey);
        hm.setHotkeyFeatureEnabled("Toggle Spotlight", s.enabled);
        hm.setHotkeyArmed("Toggle Spotlight", s.enabled && !s.triggerHotkey.empty());
        tools3000::ui::SpotlightOverlay::instance().updateSettings(s);
        tools3000::core::MessageBridge::instance().pushEvent("spotlight:stateChanged", {
            {"enabled", s.enabled},
            {"triggerHotkey", s.triggerHotkey},
            {"triggerDoubleCtrl", s.triggerDoubleCtrl},
        });
        tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {
            {"name", "Toggle Spotlight"},
            {"shortcut", s.triggerHotkey},
        });
        return {{"success", true}, {"triggerHotkey", s.triggerHotkey}};
    });
}

void HostIpcInputOverlayRoutes::registerScreenAnnotatorRoutes() {
    auto& mb = tools3000::core::MessageBridge::instance();

    mb.registerHostHandler("screenAnnotator.toggle", [](const nlohmann::json&) -> nlohmann::json {
        auto& annot = tools3000::ui::ScreenAnnotatorOverlay::instance();
        annot.toggle();
        nlohmann::json res = annot.getStateJson();
        res["success"] = true;
        return res;
    });
    mb.registerHostHandler("screenAnnotator.clear", [](const nlohmann::json&) -> nlohmann::json {
        tools3000::ui::ScreenAnnotatorOverlay::instance().clearAll();
        return {{"success", true}};
    });
    mb.registerHostHandler("screenAnnotator.getSettings", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::ui::ScreenAnnotatorOverlay::instance().getStateJson();
    });
    mb.registerHostHandler("screenAnnotator.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
        auto& annot = tools3000::ui::ScreenAnnotatorOverlay::instance();
        annot.updateSettingsFromJson(params);
        const auto cur = annot.getSettings();
        auto& hm = tools3000::core::HotkeyManager::instance();
        const auto hkDef = hm.getHotkeyDef(tools3000::ui::kScreenAnnotatorHotkeyName);
        const bool armed = cur.enabled && hkDef.has_value() && !hkDef->isEmpty();
        hm.setHotkeyFeatureEnabled(tools3000::ui::kScreenAnnotatorHotkeyName, cur.enabled);
        hm.setHotkeyArmed(tools3000::ui::kScreenAnnotatorHotkeyName, armed);
        if (params.contains("enabled")) {
            tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {
                {"name", tools3000::ui::kScreenAnnotatorHotkeyName},
                {"armed", armed},
            });
        }
        nlohmann::json res = annot.getStateJson();
        res["success"] = true;
        return res;
    });
}

void HostIpcInputOverlayRoutes::registerRemoteRoutes() {
    auto& mb = tools3000::core::MessageBridge::instance();

    mb.registerHostHandler("remote.getSettings", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::core::RemoteMasterEngine::instance().getSettings().toJson();
    });

    mb.registerHostHandler("remote.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
        if (!params.is_object()) {
            return {{"success", false}, {"error", "invalid payload"}};
        }
        auto s = tools3000::core::RemoteMasterEngine::instance().getSettings();
        if (params.contains("emergencyShortcut")) {
            if (!params["emergencyShortcut"].is_string()) {
                return {{"success", false}, {"error", "invalid_emergency_shortcut"}};
            }
            const std::string rawEmergency = params["emergencyShortcut"].get<std::string>();
            if (!rawEmergency.empty()) {
                const auto parsedEm = tools3000::core::RemoteMasterEngine::parseEmergencyShortcut(rawEmergency);
                if (!parsedEm.valid) {
                    return {
                        {"success", false},
                        {"error", "invalid_emergency_shortcut"},
                        {"conflictType", "unsafe"},
                        {"hotkey", rawEmergency}
                    };
                }
                tools3000::core::ModKey mods = tools3000::core::ModKey::None;
                if (parsedEm.ctrl)  mods = mods | tools3000::core::ModKey::Ctrl;
                if (parsedEm.alt)   mods = mods | tools3000::core::ModKey::Alt;
                if (parsedEm.shift) mods = mods | tools3000::core::ModKey::Shift;
                if (parsedEm.win)   mods = mods | tools3000::core::ModKey::Win;
                const tools3000::core::HotkeyDef emDef{mods, parsedEm.vk, false};
                if (tools3000::core::HotkeyManager::classifySafety(emDef) ==
                    tools3000::core::HotkeySafetyLevel::HardBlocked) {
                    return {
                        {"success", false},
                        {"error", "system_reserved_hotkey"},
                        {"safetyLevel", "hard_blocked"},
                        {"conflictType", "unsafe"},
                        {"hotkey", rawEmergency}
                    };
                }
                if (const auto err = tools3000::core::HotkeyConflictValidator::validateRemoteEmergencyShortcut(emDef)) {
                    return *err;
                }
                s.emergencyShortcut = emDef.toString();
            } else {
                s.emergencyShortcut.clear();
            }
        }
        if (params.contains("enabled") && params["enabled"].is_boolean()) {
            s.enabled = params["enabled"].get<bool>();
        }
        if (params.contains("hotkeyTunnelEnabled") && params["hotkeyTunnelEnabled"].is_boolean()) s.hotkeyTunnelEnabled = params["hotkeyTunnelEnabled"].get<bool>();
        if (params.contains("emergencyFlushEnabled") && params["emergencyFlushEnabled"].is_boolean()) s.emergencyFlushEnabled = params["emergencyFlushEnabled"].get<bool>();
        if (params.contains("doubleRightCtrlTrigger") && params["doubleRightCtrlTrigger"].is_boolean()) s.doubleRightCtrlTrigger = params["doubleRightCtrlTrigger"].get<bool>();
        if (params.contains("imeSanitizerEnabled") && params["imeSanitizerEnabled"].is_boolean()) s.imeSanitizerEnabled = params["imeSanitizerEnabled"].get<bool>();
        if (params.contains("targetProcesses") && params["targetProcesses"].is_array()) {
            s.targetProcesses.clear();
            for (const auto& item : params["targetProcesses"]) {
                if (item.is_string()) s.targetProcesses.push_back(item.get<std::string>());
            }
        }
        if (params.contains("targetClasses") && params["targetClasses"].is_array()) {
            s.targetClasses.clear();
            for (const auto& item : params["targetClasses"]) {
                if (item.is_string()) s.targetClasses.push_back(item.get<std::string>());
            }
        }
        tools3000::core::RemoteMasterEngine::instance().updateSettings(s);
        return {{"success", true}};
    });

    mb.registerHostHandler("remote.emergencyFlush", [](const nlohmann::json&) -> nlohmann::json {
        tools3000::core::RemoteMasterEngine::instance().flushModifiers(nullptr, true);
        return {{"success", true}};
    });
}

void HostIpcInputOverlayRoutes::registerClipboardRoutes(
    std::function<void()> registerClipboardHotkey,
    std::function<void()> syncPasteQueueOverlayConfig) {
    auto& mb = tools3000::core::MessageBridge::instance();

    mb.registerHostHandler("clipboard.getSettings", [](const nlohmann::json&) -> nlohmann::json {
        const auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
        return {
            {"enabled", s.enabled},
            {"hotkey", s.hotkey},
            {"maxItems", s.maxItems},
            {"maxDays", s.maxDays},
            {"trashRetentionDays", s.trashRetentionDays},
            {"maxImageMb", s.maxImageMb},
            {"autoPaste", s.autoPaste},
            {"plainTextByDefault", s.plainTextByDefault},
            {"captureImages", s.captureImages},
            {"captureFiles", s.captureFiles},
            {"hidePinnedInOtherCategories", s.hidePinnedInOtherCategories},
            {"hideOnBlur", s.hideOnBlur},
            {"hideOnPaste", s.hideOnPaste},
            {"hideOnPin", s.hideOnPin},
            {"dedupEnabled", s.dedupEnabled},
            {"promoteOnPaste", s.promoteOnPaste},
            {"keepOpenAfterDrag", s.keepOpenAfterDrag},
            {"singleClickPaste", s.singleClickPaste},
            {"autoFocusSearchOnShow", s.autoFocusSearchOnShow},
            {"listDensity", s.listDensity},
            {"rememberDensityPerCategory", s.rememberDensityPerCategory}, {"densityScopeHintDismissed", s.densityScopeHintDismissed || s.rememberDensityPerCategory},
            {"listDensityByCategory", tools3000::clipboard::ClipboardManager::listDensityByCategoryToJson(s.listDensityByCategory)},
            {"hasLastAnchor", s.hasLastAnchor}, {"lastX", s.lastX}, {"lastY", s.lastY}, {"lastMonitorDevice", s.lastMonitorDevice},
            {"showPreviewPane", s.showPreviewPane},
            {"minimalMode", s.minimalMode},
            {"hoverPreviewMode", s.hoverPreviewMode},
            {"windowPositionMode", s.windowPositionMode},
            {"windowWidthDip", s.windowWidthDip},
            {"singlePaneWidthDip", s.singlePaneWidthDip},
            {"splitPaneWidthDip", s.splitPaneWidthDip},
            {"windowHeightDip", s.windowHeightDip},
            {"hasFixedAnchor", s.hasFixedAnchor},
            {"fixedX", s.fixedX},
            {"fixedY", s.fixedY},
            {"fixedMonitorDevice", s.fixedMonitorDevice},
            {"lockWindowBounds", s.lockWindowBounds},
            {"excludedApps", s.excludedApps},
            {"pasteQueuePasteHotkey", s.pasteQueuePasteHotkey},
            {"pasteQueueRecordHotkey", s.pasteQueueRecordHotkey},
            {"pasteQueueAutoFillHotkey", s.pasteQueueAutoFillHotkey},
            {"pasteQueueHijackCtrlV", s.pasteQueueHijackCtrlV},
            {"pasteQueueShowOverlay", s.pasteQueueShowOverlay},
            {"pasteQueueTabDelayMs", s.pasteQueueTabDelayMs},
            {"pinPasteHotkey", tools3000::core::HotkeyManager::instance().resolveHotkeyDisplayString("Pin Paste", "F3")}
        };
    });

    mb.registerHostHandler("clipboard.updateSettings", [registerClipboardHotkey = std::move(registerClipboardHotkey), syncPasteQueueOverlayConfig = std::move(syncPasteQueueOverlayConfig)](const nlohmann::json& params) -> nlohmann::json {
        if (!params.is_object()) return {{"success", false}, {"error", "invalid payload"}};
        auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
        const bool enabledProvided = params.contains("enabled") && params["enabled"].is_boolean();
        if (enabledProvided) s.enabled = params["enabled"].get<bool>();
        if (params.contains("maxItems") && params["maxItems"].is_number_integer()) s.maxItems = params["maxItems"].get<int>();
        if (params.contains("maxDays") && params["maxDays"].is_number_integer()) s.maxDays = params["maxDays"].get<int>();
        if (params.contains("trashRetentionDays") && params["trashRetentionDays"].is_number_integer()) s.trashRetentionDays = params["trashRetentionDays"].get<int>();
        if (params.contains("maxImageMb") && params["maxImageMb"].is_number_integer()) s.maxImageMb = params["maxImageMb"].get<int>();
        if (params.contains("autoPaste") && params["autoPaste"].is_boolean()) s.autoPaste = params["autoPaste"].get<bool>();
        if (params.contains("plainTextByDefault") && params["plainTextByDefault"].is_boolean()) s.plainTextByDefault = params["plainTextByDefault"].get<bool>();
        if (params.contains("captureImages") && params["captureImages"].is_boolean()) s.captureImages = params["captureImages"].get<bool>();
        if (params.contains("captureFiles") && params["captureFiles"].is_boolean()) s.captureFiles = params["captureFiles"].get<bool>();
        if (params.contains("hidePinnedInOtherCategories") && params["hidePinnedInOtherCategories"].is_boolean()) {
            s.hidePinnedInOtherCategories = params["hidePinnedInOtherCategories"].get<bool>();
        }
        if (params.contains("hideOnBlur") && params["hideOnBlur"].is_boolean()) {
            s.hideOnBlur = params["hideOnBlur"].get<bool>();
        }
        if (params.contains("hideOnPaste") && params["hideOnPaste"].is_boolean()) {
            s.hideOnPaste = params["hideOnPaste"].get<bool>();
        }
        if (params.contains("hideOnPin") && params["hideOnPin"].is_boolean()) s.hideOnPin = params["hideOnPin"].get<bool>();
        if (params.contains("dedupEnabled") && params["dedupEnabled"].is_boolean()) s.dedupEnabled = params["dedupEnabled"].get<bool>();
        if (params.contains("promoteOnPaste") && params["promoteOnPaste"].is_boolean()) s.promoteOnPaste = params["promoteOnPaste"].get<bool>();
        if (params.contains("keepOpenAfterDrag") && params["keepOpenAfterDrag"].is_boolean()) {
            s.keepOpenAfterDrag = params["keepOpenAfterDrag"].get<bool>();
        }
        if (params.contains("singleClickPaste") && params["singleClickPaste"].is_boolean()) {
            s.singleClickPaste = params["singleClickPaste"].get<bool>();
        }
        if (params.contains("autoFocusSearchOnShow") && params["autoFocusSearchOnShow"].is_boolean()) {
            s.autoFocusSearchOnShow = params["autoFocusSearchOnShow"].get<bool>();
        }
        (void)tools3000::clipboard::ClipboardManager::applyDensitySettingsPatch(s, params); // handles "listDensity", "rememberDensityPerCategory", "listDensityByCategory", "resetListDensityByCategory"
        if (params.contains("hoverPreviewMode") && params["hoverPreviewMode"].is_string()) {
            s.hoverPreviewMode = tools3000::clipboard::ClipboardManager::normalizeHoverPreviewMode(
                params["hoverPreviewMode"].get<std::string>());
        }
        // handles "showPreviewPane", "minimalMode", "windowPositionMode", "windowWidthDip", "singlePaneWidthDip", "splitPaneWidthDip", "windowHeightDip", "hasFixedAnchor", "fixedX", "fixedY", "fixedMonitorDevice", "lockWindowBounds"
        const bool placementChanged = tools3000::ui::ClipboardPopupPolicy::applyPlacementSettingsPatch(s, params);
        if (params.contains("excludedApps") && params["excludedApps"].is_string()) s.excludedApps = params["excludedApps"].get<std::string>();
        bool pasteQueueConfigChanged = false;
        if (params.contains("pasteQueueHijackCtrlV") && params["pasteQueueHijackCtrlV"].is_boolean()) {
            s.pasteQueueHijackCtrlV = params["pasteQueueHijackCtrlV"].get<bool>();
            pasteQueueConfigChanged = true;
        }
        if (params.contains("pasteQueueShowOverlay") && params["pasteQueueShowOverlay"].is_boolean()) {
            s.pasteQueueShowOverlay = params["pasteQueueShowOverlay"].get<bool>();
            pasteQueueConfigChanged = true;
        }
        if (params.contains("pasteQueueTabDelayMs") && params["pasteQueueTabDelayMs"].is_number_integer()) {
            s.pasteQueueTabDelayMs = params["pasteQueueTabDelayMs"].get<int>();
            pasteQueueConfigChanged = true;
        }

        struct ClipboardHotkeyFieldSpec {
            const char* jsonKey;
            const char* regName;
            std::string* targetField;
            bool affectsPasteQueue;
        };
        const std::array<ClipboardHotkeyFieldSpec, 4> hkSpecs{{
            {"hotkey", "Toggle Clipboard", &s.hotkey, false},
            {"pasteQueuePasteHotkey", "Paste Queue Next", &s.pasteQueuePasteHotkey, true},
            {"pasteQueueRecordHotkey", "Toggle Paste Queue Recording", &s.pasteQueueRecordHotkey, true},
            {"pasteQueueAutoFillHotkey", "Paste Queue Auto-Fill Tab", &s.pasteQueueAutoFillHotkey, true},
        }};

        // 前置校验所有提交的剪贴板/粘贴队列热键字段（合法性、安全分级、批内互撞与全局冲突），失败绝不落盘
        auto& hm = tools3000::core::HotkeyManager::instance();
        std::array<std::optional<std::string>, 4> validatedValues{};
        std::unordered_map<std::string, std::string> effectiveBatchKeys;
        for (size_t i = 0; i < hkSpecs.size(); ++i) {
            const auto& spec = hkSpecs[i];
            if (!params.contains(spec.jsonKey)) {
                if (!spec.targetField->empty()) {
                    if (const auto curDef = tools3000::core::HotkeyDef::fromString(*spec.targetField)) {
                        effectiveBatchKeys.emplace(curDef->toString(), spec.regName);
                    }
                }
                continue;
            }
            if (!params[spec.jsonKey].is_string()) {
                return {{"success", false}, {"error", "invalid hotkey"}, {"field", spec.jsonKey}};
            }
            const std::string raw = params[spec.jsonKey].get<std::string>();
            if (raw.empty()) {
                validatedValues[i] = std::string{};
                continue;
            }
            const auto parsed = tools3000::core::HotkeyDef::fromString(raw);
            if (!parsed || !parsed->isSafe()) {
                return {
                    {"success", false},
                    {"error", "invalid hotkey"},
                    {"conflictType", "unsafe"},
                    {"field", spec.jsonKey},
                    {"hotkey", raw}
                };
            }
            if (tools3000::core::HotkeyManager::classifySafety(*parsed) ==
                tools3000::core::HotkeySafetyLevel::HardBlocked) {
                return {
                    {"success", false},
                    {"error", "system_reserved_hotkey"},
                    {"safetyLevel", "hard_blocked"},
                    {"conflictType", "unsafe"},
                    {"field", spec.jsonKey},
                    {"hotkey", raw}
                };
            }
            const std::string canonical = parsed->toString();
            if (const auto dupIt = effectiveBatchKeys.find(canonical); dupIt != effectiveBatchKeys.end()) {
                return {
                    {"success", false},
                    {"error", tools3000::core::UiI18n::trFmtUtf8("与 [{0}] 冲突", "Conflicts with [{0}]", {dupIt->second})},
                    {"conflictType", "internal"},
                    {"conflictWith", dupIt->second},
                    {"field", spec.jsonKey},
                    {"hotkey", canonical}
                };
            }
            const auto conflict = hm.checkConflict(*parsed, spec.regName);
            if (conflict.hasConflict) {
                return {
                    {"success", false},
                    {"error", conflict.conflictWith.empty() ? std::string("hotkey conflict") : conflict.conflictWith},
                    {"conflictType", conflict.conflictType},
                    {"conflictWith", conflict.conflictWith},
                    {"field", spec.jsonKey},
                    {"hotkey", canonical}
                };
            }
            effectiveBatchKeys.emplace(canonical, spec.regName);
            validatedValues[i] = canonical;
        }

        bool hotkeyChanged = false;
        for (size_t i = 0; i < hkSpecs.size(); ++i) {
            if (!validatedValues[i].has_value()) continue;
            *hkSpecs[i].targetField = *validatedValues[i];
            tools3000::core::ConfigManager::instance().set<std::string>(
                std::string("/hotkeys/") + hkSpecs[i].regName, *validatedValues[i]);
            hotkeyChanged = true;
            if (hkSpecs[i].affectsPasteQueue) {
                pasteQueueConfigChanged = true;
            }
        }

        const bool saved = tools3000::clipboard::ClipboardManager::instance().updateSettings(s);
        if (placementChanged) {
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                tools3000::ui::activeClipboardPopupHost().applyPlacementSettingsNow();
            });
        }
        if (enabledProvided || hotkeyChanged) {
            registerClipboardHotkey();
            tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", "clipboard"}});
        } else if (pasteQueueConfigChanged) {
            syncPasteQueueOverlayConfig();
        }
        if (enabledProvided) {
            if (!s.enabled) {
                tools3000::clipboard::ClipboardManager::instance().clearPasteQueue();
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    tools3000::ui::SlintClipboardWindow::instance().cancelStartupWarmup();
                    tools3000::ui::activeClipboardPopupHost().hide();
                    tools3000::ui::destroyAllClipboardPopupHosts();
                    tools3000::ui::PasteQueueOverlay::instance().hideNow();
                });
            } else {
                tools3000::clipboard::ClipboardManager::instance().triggerDeferredStoreLoad();
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    tools3000::ui::SlintClipboardWindow::instance().scheduleStartupWarmupIfEnabled();
                });
            }
            tools3000::core::MessageBridge::instance().pushEvent("clipboard:stateChanged", {{"enabled", s.enabled}});
            tools3000::core::MessageBridge::instance().pushEvent("plugins:changed", {{"id", "clipboard"}, {"enabled", s.enabled}});
        }
        return {{"success", saved}};
    });

    mb.registerHostHandler("clipboard.clearHistory", [](const nlohmann::json& params) -> nlohmann::json {
        const bool keepPinned = params.is_object() ? params.value("keepPinned", true) : true;
        const uint32_t removed = tools3000::clipboard::ClipboardManager::instance().clearHistory(keepPinned);
        return {{"success", true}, {"removed", removed}};
    });

    mb.registerHostHandler("clipboard.getStats", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::clipboard::ClipboardManager::instance().getStats();
    });

    mb.registerHostHandler("clipboard.openDataDir", [](const nlohmann::json&) -> nlohmann::json {
        const auto dir = tools3000::clipboard::ClipboardManager::instance().getDataDir();
        if (!dir.empty()) {
            const bool ok = tools3000::core::WinUtils::openDirectory(dir.wstring());
            return {{"success", ok}};
        }
        return {{"success", false}};
    });

    tools3000::core::HotkeyManager::instance().setContextualPinPasteHandler([]() -> bool {
        auto& cw = tools3000::ui::activeClipboardPopupHost();
        const bool visible = cw.isVisible();
        const bool pinned = cw.isPinned();
        const bool fg = visible && cw.isForegroundActive();
        const uint64_t imageItemId = cw.activeSelectedImageId();
        if (!tools3000::core::shouldConsumeContextualPinPaste(visible, pinned, fg, imageItemId)) {
            return false;
        }
        const auto blobPath = tools3000::clipboard::ClipboardManager::instance().resolveImageBlobPath(imageItemId);
        std::error_code ec;
        if (blobPath.empty() || !std::filesystem::exists(blobPath, ec)) {
            return false;
        }
        // 图钉置顶态尊重用户固定意图不自动关闭面板；常规无焦点/浮窗态贴图后自动隐藏
        if (!pinned) {
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                tools3000::ui::activeClipboardPopupHost().hide();
            });
        }
        tools3000::core::EventBus::instance().publish(tools3000::core::ActionPinImageFileEvent{
            tools3000::core::WinUtils::wstringToUtf8(blobPath.wstring()),
            false,
            false
        });
        return true;
    });

    mb.registerHostHandler("clipboard.captureFixedPlacement", [](const nlohmann::json&) -> nlohmann::json {
        bool captured = false;
        auto runCapture = [&captured]() {
            auto& cw = tools3000::ui::activeClipboardPopupHost();
            if (!cw.isVisible()) {
                cw.show(GetModuleHandleW(nullptr));
                captured = false;
            } else {
                captured = cw.captureCurrentBoundsAsFixed();
            }
        };
        auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
        if (dispatcher.isOwnerThread()) {
            runCapture();
        } else {
            dispatcher.post([]() {
                auto& cw = tools3000::ui::activeClipboardPopupHost();
                if (!cw.isVisible()) {
                    cw.show(GetModuleHandleW(nullptr));
                } else {
                    cw.captureCurrentBoundsAsFixed();
                }
            });
        }
        const auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
        nlohmann::json settingsSnap = {
            {"windowPositionMode", s.windowPositionMode},
            {"windowWidthDip", s.windowWidthDip},
            {"windowHeightDip", s.windowHeightDip},
            {"hasFixedAnchor", s.hasFixedAnchor},
            {"fixedX", s.fixedX},
            {"fixedY", s.fixedY},
            {"fixedMonitorDevice", s.fixedMonitorDevice},
            {"lockWindowBounds", s.lockWindowBounds}
        };
        return {
            {"success", true},
            {"captured", captured},
            {"settings", settingsSnap},
            {"windowPositionMode", s.windowPositionMode},
            {"windowWidthDip", s.windowWidthDip},
            {"windowHeightDip", s.windowHeightDip},
            {"hasFixedAnchor", s.hasFixedAnchor},
            {"fixedX", s.fixedX},
            {"fixedY", s.fixedY},
            {"fixedMonitorDevice", s.fixedMonitorDevice},
            {"lockWindowBounds", s.lockWindowBounds}
        };
    });

    mb.registerHostHandler("clipboard.resetPlacement", [](const nlohmann::json&) -> nlohmann::json {
        auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
        if (dispatcher.isOwnerThread()) {
            tools3000::ui::activeClipboardPopupHost().resetPlacementToDefault();
        } else {
            dispatcher.post([]() {
                tools3000::ui::activeClipboardPopupHost().resetPlacementToDefault();
            });
        }
        const auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
        return {
            {"success", true},
            {"settings", {
                {"windowPositionMode", s.windowPositionMode},
                {"windowWidthDip", s.windowWidthDip},
                {"windowHeightDip", s.windowHeightDip},
                {"hasFixedAnchor", s.hasFixedAnchor},
                {"fixedX", s.fixedX},
                {"fixedY", s.fixedY},
                {"fixedMonitorDevice", s.fixedMonitorDevice},
                {"lockWindowBounds", s.lockWindowBounds}
            }}
        };
    });
}

void HostIpcInputOverlayRoutes::registerTextExpanderRoutes() {
    auto& mb = tools3000::core::MessageBridge::instance();
    mb.registerHostHandler("textExpander.getSettings", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::text_expander::TextExpanderManager::instance().getSettingsJson();
    });
    mb.registerHostHandler("textExpander.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::text_expander::TextExpanderManager::instance().updateSettings(params);
    });
    mb.registerHostHandler("textExpander.listRules", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::text_expander::TextExpanderManager::instance().listRulesJson();
    });
    mb.registerHostHandler("textExpander.upsertRule", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::text_expander::TextExpanderManager::instance().upsertRule(params);
    });
    mb.registerHostHandler("textExpander.deleteRule", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::text_expander::TextExpanderManager::instance().deleteRule(
            params.is_object() ? params.value("id", std::string{}) : std::string{});
    });
    mb.registerHostHandler("textExpander.toggleRule", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::text_expander::TextExpanderManager::instance().toggleRule(
            params.is_object() ? params.value("id", std::string{}) : std::string{},
            params.is_object() ? params.value("enabled", true) : true);
    });
    mb.registerHostHandler("textExpander.importRules", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::text_expander::TextExpanderManager::instance().importRules(params);
    });
    mb.registerHostHandler("textExpander.exportRules", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::text_expander::TextExpanderManager::instance().exportRulesJson();
    });
    mb.registerHostHandler("textExpander.testRule", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::text_expander::TextExpanderManager::instance().testRuleJson(params);
    });
}

void HostIpcInputOverlayRoutes::registerKeyboardAndMouseRemapperRoutes() {
    auto& mb = tools3000::core::MessageBridge::instance();
    mb.registerHostHandler("keyboardRemapper.getSettings", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::keyboard_remapper::KeyboardRemapper::instance().getSettingsJson();
    });
    mb.registerHostHandler("keyboardRemapper.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::keyboard_remapper::KeyboardRemapper::instance().updateSettings(params);
    });
    mb.registerHostHandler("keyboardRemapper.applyPreset", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::keyboard_remapper::KeyboardRemapper::instance().applyPreset(
            params.is_object() ? params.value("preset", params.value("presetId", std::string("arrows_ijkl"))) : std::string("arrows_ijkl"));
    });
    mb.registerHostHandler("keyboardRemapper.testLaunchProgram", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::keyboard_remapper::KeyboardRemapper::instance().testLaunchProgram(
            (params.is_object() && params.contains("program")) ? params["program"] : params);
    });
    mb.registerHostHandler("keyboardRemapper.browseProgram", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::keyboard_remapper::KeyboardRemapper::instance().browseProgram(nullptr);
    });
    tools3000::keyboard_remapper::MouseRemapper::instance().initializeAndRegisterIpc();
}

void HostIpcInputOverlayRoutes::registerWindowManagerRoutes() {
    auto& mb = tools3000::core::MessageBridge::instance();
    mb.registerHostHandler("windowManager.getSettings", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::core::WindowKitController::instance().getSettingsJson();
    });
    mb.registerHostHandler("windowManager.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::core::WindowKitController::instance().updateSettings(params);
    });
    mb.registerHostHandler("windowManager.execAction", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string action = params.is_object() ? params.value("action", std::string{}) : std::string{};
        nlohmann::json arg = (params.is_object() && params.contains("arg")) ? params["arg"] : params;
        if (action == "open_layout_editor" || action == "openLayoutEditor") {
            if (!arg.is_object()) {
                arg = nlohmann::json::object();
            }
            if (HWND gpuiSettings = findGpuiSettingsWindow();
                gpuiSettings && IsWindowVisible(gpuiSettings)) {
                arg["restoreSettingsHwnd"] = reinterpret_cast<int64_t>(gpuiSettings);
                tools3000::core::MainThreadDispatcher::instance().post([gpuiSettings]() {
                    if (IsWindow(gpuiSettings)) {
                        ShowWindow(gpuiSettings, SW_HIDE);
                    }
                });
            }
        }
        return tools3000::core::WindowKitController::instance().execAction(action, arg);
    });
    mb.registerHostHandler("windowManager.getMonitors", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::core::WindowKitController::instance().getMonitorsJson();
    });
    mb.registerHostHandler("windowManager.getVirtualDesktops", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::core::WindowKitController::instance().getVirtualDesktopsJson();
    });
    mb.registerHostHandler("windowManager.captureWorkspace", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string name = params.is_object() ? params.value("name", std::string{}) : std::string{};
        return tools3000::core::WindowKitController::instance().captureWorkspaceJson(name);
    });
    mb.registerHostHandler("windowManager.startWorkspaceCapture", [](const nlohmann::json& params) -> nlohmann::json {
        nlohmann::json arg = params.is_object() ? params : nlohmann::json::object();
        if (HWND gpuiSettings = findGpuiSettingsWindow();
            gpuiSettings && IsWindowVisible(gpuiSettings)) {
            arg["restoreSettingsHwnd"] = reinterpret_cast<int64_t>(gpuiSettings);
            tools3000::core::MainThreadDispatcher::instance().post([gpuiSettings]() {
                if (IsWindow(gpuiSettings)) {
                    ShowWindow(gpuiSettings, SW_HIDE);
                }
            });
        }
        return tools3000::core::WindowKitController::instance().startWorkspaceCapture(arg);
    });
    mb.registerHostHandler("windowManager.createWorkspaceShortcut", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string wsId = params.is_object() ? params.value("workspaceId", std::string{}) : std::string{};
        const std::string name = params.is_object() ? params.value("name", std::string{}) : std::string{};
        return tools3000::core::WindowKitController::instance().createWorkspaceShortcutJson(wsId, name);
    });
    mb.registerHostHandler("windowManager.auditBindings", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::core::WindowKitController::instance().auditBindingsJson();
    });
    mb.registerHostHandler("windowManager.cleanStaleBindings", [](const nlohmann::json& params) -> nlohmann::json {
        const bool cleanMonitors = params.is_object() ? params.value("cleanOfflineMonitors", true) : true;
        const bool cleanDesktops = params.is_object() ? params.value("cleanRemovedDesktops", true) : true;
        return tools3000::core::WindowKitController::instance().cleanStaleBindingsJson(cleanMonitors, cleanDesktops);
    });
    mb.registerHostHandler("windowManager.previewBorderStyle", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::core::WindowKitController::instance().previewBorderStyle(params);
    });
    mb.registerHostHandler("windowManager.importPowerToysLayouts", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string src = params.is_object() ? params.value("sourcePath", std::string{}) : std::string{};
        return tools3000::core::WindowKitController::instance().importPowerToysLayoutsJson(src);
    });
    mb.registerHostHandler("windowManager.getRuntimeStats", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::core::WindowKitController::instance().getRuntimeStatsJson();
    });
    mb.registerHostHandler("windowManager.browseFolder", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::core::WindowKitController::instance().browseWorkspaceFolderJson();
    });
    mb.registerHostHandler("windowManager.browseExecutable", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::core::WindowKitController::instance().browseWorkspaceExecutableJson();
    });
}

void HostIpcInputOverlayRoutes::registerRemoteTailRoutes() {
    auto& mb = tools3000::core::MessageBridge::instance();
    mb.registerHostHandler("remote.resetDefaults", [](const nlohmann::json&) -> nlohmann::json {
        tools3000::core::RemoteMasterEngine::instance().resetDefaults();
        return {{"success", true}};
    });

    mb.registerHostHandler("remote.getState", [](const nlohmann::json&) -> nlohmann::json {
        return {
            {"isRemoteForeground", tools3000::core::RemoteMasterEngine::instance().isRemoteForeground()},
            {"imeSanitized", tools3000::core::RemoteMasterEngine::instance().isImeSanitized()},
            {"activeProcess", tools3000::core::RemoteMasterEngine::instance().getActiveRemoteProcess()}
        };
    });
}

}  // namespace tools3000::host
