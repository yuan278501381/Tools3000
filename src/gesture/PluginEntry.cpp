#include "core/plugin/IPlugin.h"
#include "core/logger/Logger.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/ipc/MessageBridge.h"
#include "core/ipc/WindowKitController.h"
#include "core/config/ConfigManager.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/SystemPowerPolicy.h"
#include "core/utils/WinUtils.h"
#include "gesture/GestureEngine.h"
#include "gesture/GestureShapeLibrary.h"
#include "gesture/MouseHook.h"
#include "gesture/BuiltinCommands.h"
#include "gesture/HotCornerEngine.h"
#include "gesture/HotCornerConfigCodec.h"
#include "gesture/HotZoneIndicatorOverlay.h"
#include "gesture/GestureTrailOverlay.h"
#include "gesture/GestureInputPolicy.h"
#include "core/Tools3000Version.h"
#include <algorithm>
#include <array>
#include <charconv>
#include <cmath>
#include <filesystem>
#include <fstream>
#include <optional>
#include <string_view>
#include <unordered_set>
#include <windows.h>

namespace tools3000::gesture {

namespace {

constexpr std::array<std::pair<const char*, HotZone>, 4> kLegacyHotCorners{{
    {"topLeft", HotZone::TopLeft},
    {"topRight", HotZone::TopRight},
    {"bottomLeft", HotZone::BottomLeft},
    {"bottomRight", HotZone::BottomRight},
}};

std::string hotCornerParamConfigKey(const char* cornerKey) {
    return std::string(cornerKey) + "Param";
}

void loadHotCornerStateFromConfig(HotCornerEngine& hce) {
    auto& cfg = tools3000::core::ConfigManager::instance();
    const nlohmann::json section = cfg.get<nlohmann::json>("/gesture/hotCorners", nlohmann::json::object());
    HotZoneProfile shared{};
    std::unordered_map<std::string, MonitorHotZoneOverride> monitors;
    bool enabled = false;
    bool autoBypassFullscreen = true;
    int triggerDelay = 300;
    bool showZoneIndicator = true;
    bool ignoreSharedEdges = true;
    hotcorner_codec::loadHotCornerSectionFromJson(
        section,
        shared,
        monitors,
        enabled,
        autoBypassFullscreen,
        triggerDelay,
        showZoneIndicator,
        ignoreSharedEdges);

    hce.setSharedProfile(shared);
    hce.setMonitorOverrides(monitors);
    hce.setEnabled(enabled);
    hce.setAutoBypassFullscreen(autoBypassFullscreen);
    hce.setTriggerDelay(triggerDelay);
    hce.setShowZoneIndicator(showZoneIndicator);
    hce.setIgnoreSharedEdges(ignoreSharedEdges);
}

nlohmann::json updateHotCornerSettings(const nlohmann::json& params) {
    using json = nlohmann::json;
    if (!params.is_object() || params.empty()) {
        return {{"success", false}, {"error", "no hot-corner settings supplied"}};
    }

    static const std::unordered_set<std::string> allowedKeys = {
        "schemaInitialized",
        "enabled", "autoBypassFullscreen", "delay", "triggerDelay",
        "showZoneIndicator", "ignoreSharedEdges",
        "corners", "shared", "monitors",
        "zoneUpdate", "zoneBatchUpdate", "clearZone", "monitorOverride",
        "topLeft", "topRight", "bottomLeft", "bottomRight",
        "topLeftParam", "topRightParam", "bottomLeftParam", "bottomRightParam"
    };
    for (const auto& [key, value] : params.items()) {
        if (!allowedKeys.contains(key)) {
            return {{"success", false}, {"error", "unsupported setting: " + key}};
        }
    }
    if (params.contains("schemaInitialized") && !params["schemaInitialized"].is_boolean()) {
        return {{"success", false}, {"error", "schemaInitialized must be boolean"}};
    }

    auto& engine = HotCornerEngine::instance();
    bool enabled = engine.isEnabled();
    bool autoBypassFullscreen = engine.autoBypassFullscreen();
    int triggerDelay = engine.triggerDelay();
    bool showZoneIndicator = engine.showZoneIndicator();
    bool ignoreSharedEdges = engine.ignoreSharedEdges();
    HotZoneProfile shared = engine.getSharedProfile();
    auto monitors = engine.getMonitorOverrides();

    if (params.contains("enabled")) {
        if (!params["enabled"].is_boolean()) {
            return {{"success", false}, {"error", "enabled must be boolean"}};
        }
        enabled = params["enabled"].get<bool>();
    }
    if (params.contains("autoBypassFullscreen")) {
        if (!params["autoBypassFullscreen"].is_boolean()) {
            return {{"success", false}, {"error", "autoBypassFullscreen must be boolean"}};
        }
        autoBypassFullscreen = params["autoBypassFullscreen"].get<bool>();
    }
    if (params.contains("showZoneIndicator")) {
        if (!params["showZoneIndicator"].is_boolean()) {
            return {{"success", false}, {"error", "showZoneIndicator must be boolean"}};
        }
        showZoneIndicator = params["showZoneIndicator"].get<bool>();
    }
    if (params.contains("ignoreSharedEdges")) {
        if (!params["ignoreSharedEdges"].is_boolean()) {
            return {{"success", false}, {"error", "ignoreSharedEdges must be boolean"}};
        }
        ignoreSharedEdges = params["ignoreSharedEdges"].get<bool>();
    }

    const char* delayKey = params.contains("delay") ? "delay" :
                           (params.contains("triggerDelay") ? "triggerDelay" : nullptr);
    if (delayKey) {
        if (!params[delayKey].is_number_integer()) {
            return {{"success", false}, {"error", "delay must be an integer"}};
        }
        triggerDelay = std::clamp(params[delayKey].get<int>(), 100, 2000);
    }

    if (params.contains("shared")) {
        if (!params["shared"].is_object()) {
            return {{"success", false}, {"error", "shared must be an object"}};
        }
        shared = hotcorner_codec::profileFromJson(params["shared"]);
    }

    if (params.contains("monitors")) {
        if (!params["monitors"].is_object()) {
            return {{"success", false}, {"error", "monitors must be an object"}};
        }
        monitors.clear();
        for (const auto& [rawMonId, monVal] : params["monitors"].items()) {
            if (!monVal.is_object()) continue;
            const std::string monId = normalizeMonitorDeviceKey(rawMonId);
            MonitorHotZoneOverride ov;
            ov.mode = monitorScopeModeFromString(monVal.value("mode", "inherit"));
            if (monVal.contains("zones") && monVal["zones"].is_object()) {
                ov.profile = hotcorner_codec::profileFromJson(monVal["zones"]);
            }
            if (ov.mode != MonitorScopeMode::Inherit || ov.profile.hasAnyAction()) {
                monitors[monId] = std::move(ov);
            }
        }
    }

    // 兼容旧版 corners.<corner> 对象写入（映射到 shared.<corner>.hover）
    if (params.contains("corners")) {
        if (!params["corners"].is_object()) {
            return {{"success", false}, {"error", "corners must be an object"}};
        }
        for (const auto& [key, value] : params["corners"].items()) {
            const auto known = std::ranges::find_if(kLegacyHotCorners, [&key](const auto& entry) {
                return key == entry.first;
            });
            if (known == kLegacyHotCorners.end()) {
                return {{"success", false}, {"error", "unsupported corner: " + key}};
            }
            const auto parsed = hotcorner_codec::parseActionJson(value);
            if (!parsed) {
                return {{"success", false}, {"error", "invalid command for " + key}};
            }
            shared.set(known->second, HotZoneTrigger::Hover, *parsed);
        }
    }

    // 兼容旧版顶层 topLeft..bottomRight 与 *Param 写入
    for (const auto& [key, zone] : kLegacyHotCorners) {
        if (params.contains(key)) {
            const auto parsed = hotcorner_codec::parseActionJson(params[key]);
            if (!parsed) {
                return {{"success", false}, {"error", std::string("invalid command for ") + key}};
            }
            shared.set(zone, HotZoneTrigger::Hover, *parsed);
        }
        const std::string paramKey = hotCornerParamConfigKey(key);
        if (params.contains(paramKey)) {
            if (!params[paramKey].is_string()) {
                return {{"success", false}, {"error", "invalid commandParam for " + std::string(key)}};
            }
            auto cur = shared.get(zone, HotZoneTrigger::Hover);
            cur.commandParam = hotcorner_codec::trimParam(params[paramKey].get<std::string>());
            shared.set(zone, HotZoneTrigger::Hover, cur);
        }
    }

    // 辅助：按 monitorId 解析目标可变 HotZoneProfile（空或 "shared" 表示共用方案）
    auto resolveMutableTargetProfile = [&](const std::string& rawMonId) -> HotZoneProfile& {
        const std::string trimmed = hotcorner_codec::trimParam(rawMonId);
        if (trimmed.empty() || trimmed == "shared") {
            return shared;
        }
        const std::string normId = normalizeMonitorDeviceKey(trimmed);
        auto& ov = monitors[normId];
        if (ov.mode != MonitorScopeMode::Custom) {
            if (!ov.profile.hasAnyAction()) {
                ov.profile = shared;
            }
            ov.mode = MonitorScopeMode::Custom;
        }
        return ov.profile;
    };

    // 新版：单显示器作用域模式切换（inherit / custom / disabled + 可选 copyFromShared）
    if (params.contains("monitorOverride")) {
        const auto& mo = params["monitorOverride"];
        if (!mo.is_object() || !mo.contains("monitorId") || !mo["monitorId"].is_string()) {
            return {{"success", false}, {"error", "invalid monitorOverride payload"}};
        }
        const std::string monId = normalizeMonitorDeviceKey(mo["monitorId"].get<std::string>());
        const MonitorScopeMode mode = monitorScopeModeFromString(mo.value("mode", "inherit"));
        const bool copyFromShared = mo.value("copyFromShared", false);
        if (mode == MonitorScopeMode::Inherit) {
            monitors.erase(monId);
        } else {
            auto& ov = monitors[monId];
            if (copyFromShared || (mode == MonitorScopeMode::Custom && !ov.profile.hasAnyAction())) {
                ov.profile = shared;
            }
            ov.mode = mode;
        }
    }

    // 新版：单热区单模态精准更新
    if (params.contains("zoneUpdate")) {
        const auto& zu = params["zoneUpdate"];
        if (!zu.is_object() || !zu.contains("zone") || !zu["zone"].is_string() ||
            !zu.contains("trigger") || !zu["trigger"].is_string() || !zu.contains("action")) {
            return {{"success", false}, {"error", "invalid zoneUpdate payload"}};
        }
        const auto zoneOpt = hotZoneFromKey(zu["zone"].get<std::string>());
        const auto trigOpt = hotZoneTriggerFromKey(zu["trigger"].get<std::string>());
        if (!zoneOpt || !trigOpt) {
            return {{"success", false}, {"error", "unsupported zone or trigger in zoneUpdate"}};
        }
        const auto parsed = hotcorner_codec::parseActionJson(zu["action"]);
        if (!parsed) {
            return {{"success", false}, {"error", "invalid action in zoneUpdate"}};
        }
        const std::string monId = zu.value("monitorId", std::string{});
        resolveMutableTargetProfile(monId).set(*zoneOpt, *trigOpt, *parsed);
    }

    // 新版：单热区多模态批量更新（如滚轮上下成对预设）
    if (params.contains("zoneBatchUpdate")) {
        const auto& zbu = params["zoneBatchUpdate"];
        if (!zbu.is_object() || !zbu.contains("zone") || !zbu["zone"].is_string() ||
            !zbu.contains("triggers") || !zbu["triggers"].is_object()) {
            return {{"success", false}, {"error", "invalid zoneBatchUpdate payload"}};
        }
        const auto zoneOpt = hotZoneFromKey(zbu["zone"].get<std::string>());
        if (!zoneOpt) {
            return {{"success", false}, {"error", "unsupported zone in zoneBatchUpdate"}};
        }
        const std::string monId = zbu.value("monitorId", std::string{});
        auto& targetProf = resolveMutableTargetProfile(monId);
        for (const auto& [trigKey, actVal] : zbu["triggers"].items()) {
            const auto trigOpt = hotZoneTriggerFromKey(trigKey);
            if (!trigOpt) {
                return {{"success", false}, {"error", "unsupported trigger: " + trigKey}};
            }
            const auto parsed = hotcorner_codec::parseActionJson(actVal);
            if (!parsed) {
                return {{"success", false}, {"error", "invalid action for trigger: " + trigKey}};
            }
            targetProf.set(*zoneOpt, *trigOpt, *parsed);
        }
    }

    // 新版：清空指定热区全部 6 个交互模态
    if (params.contains("clearZone")) {
        const auto& cz = params["clearZone"];
        if (!cz.is_object() || !cz.contains("zone") || !cz["zone"].is_string()) {
            return {{"success", false}, {"error", "invalid clearZone payload"}};
        }
        const auto zoneOpt = hotZoneFromKey(cz["zone"].get<std::string>());
        if (!zoneOpt) {
            return {{"success", false}, {"error", "unsupported zone in clearZone"}};
        }
        const std::string monId = cz.value("monitorId", std::string{});
        resolveMutableTargetProfile(monId).zone(*zoneOpt) = HotZoneSlotSet{};
    }

    const json storageSection = hotcorner_codec::buildStorageSectionJson(
        shared, monitors, enabled, autoBypassFullscreen, triggerDelay, showZoneIndicator, ignoreSharedEdges);

    // Issue #399 / #416: shared 与 monitors 属于动态键紧凑 Map（清空的热区/模态或回归 inherit 的显示器会省略对应键）；
    // 必须使用整节原子替换 ConfigManager::set 而非 RFC 7396 mergePatch，并配合 schemaInitialized=true
    // 彻底杜绝已删除默认配置或云同步剥离空对象后的幽灵复活。
    if (!tools3000::core::ConfigManager::instance().set<nlohmann::json>(
            "/gesture/hotCorners", storageSection)) {
        return {{"success", false}, {"error", "failed to persist hot-corner settings"}};
    }

    engine.setSharedProfile(shared);
    engine.setMonitorOverrides(monitors);
    engine.setEnabled(enabled);
    engine.setAutoBypassFullscreen(autoBypassFullscreen);
    engine.setTriggerDelay(triggerDelay);
    engine.setShowZoneIndicator(showZoneIndicator);
    engine.setIgnoreSharedEdges(ignoreSharedEdges);
    if (enabled) {
        engine.start();
    } else {
        engine.stop();
    }
    return {{"success", true}, {"settings", storageSection}};
}

tools3000::core::HotkeyDef configuredHotkey(const std::string& name,
                                       const tools3000::core::HotkeyDef& fallback) {
    const auto text = tools3000::core::ConfigManager::instance().get<std::string>(
        "/hotkeys/" + name, fallback.toString());
    if (text.empty()) return {};
    return tools3000::core::HotkeyDef::fromString(text).value_or(fallback);
}

void applyAllowedScreenRecordToken(std::string_view rawToken, uint32_t& mask, bool& allowButtonWheel) {
    std::string token;
    token.reserve(rawToken.size());
    for (unsigned char ch : rawToken) {
        if (!std::isspace(ch)) {
            token.push_back(static_cast<char>(std::tolower(ch)));
        }
    }
    if (token.empty()) return;

    if (token == "all" || token == "*") {
        mask |= ScreenRecordOptions::kDefaultAllowedTriggerMask;
        allowButtonWheel = true;
    } else if (token == "right" || token == "rbutton") {
        mask |= GestureTriggerMask::Right;
    } else if (token == "middle" || token == "mbutton") {
        mask |= GestureTriggerMask::Middle;
    } else if (token == "x1" || token == "xbutton1" || token == "side1") {
        mask |= GestureTriggerMask::X1;
    } else if (token == "x2" || token == "xbutton2" || token == "side2") {
        mask |= GestureTriggerMask::X2;
    } else if (token == "side") {
        mask |= GestureTriggerMask::X1 | GestureTriggerMask::X2;
    } else if (token == "left" || token == "lbutton" || token == "left_mod" || token == "left+mod") {
        mask |= GestureTriggerMask::Left;
    } else if (token == "wheel") {
        allowButtonWheel = true;
        mask |= GestureTriggerMask::AnyEdgeWheel;
    } else if (token == "button_wheel") {
        allowButtonWheel = true;
    } else if (token == "edge" || token == "edges") {
        mask |= GestureTriggerMask::AnyEdge;
    } else if (token == "edge_slide") {
        mask |= GestureTriggerMask::AnyEdgeSlide |
                GestureTriggerMask::EdgeTopRight |
                GestureTriggerMask::EdgeTopMiddle |
                GestureTriggerMask::EdgeTopLeft;
    } else if (token == "edge_wheel") {
        mask |= GestureTriggerMask::AnyEdgeWheel;
    } else if (token == "edge_click" || token == "edge_middle_click") {
        mask |= GestureTriggerMask::AnyEdgeMiddleClick;
    } else if (token == "edge_top_slide") {
        mask |= GestureTriggerMask::EdgeTopSlide |
                GestureTriggerMask::EdgeTopRight |
                GestureTriggerMask::EdgeTopMiddle |
                GestureTriggerMask::EdgeTopLeft;
    } else if (token == "edge_bottom_slide") {
        mask |= GestureTriggerMask::EdgeBottomSlide;
    } else if (token == "edge_left_slide") {
        mask |= GestureTriggerMask::EdgeLeftSlide;
    } else if (token == "edge_right_slide") {
        mask |= GestureTriggerMask::EdgeRightSlide;
    } else if (token == "edge_top_wheel") {
        mask |= GestureTriggerMask::EdgeTopWheel;
    } else if (token == "edge_bottom_wheel") {
        mask |= GestureTriggerMask::EdgeBottomWheel;
    } else if (token == "edge_left_wheel") {
        mask |= GestureTriggerMask::EdgeLeftWheel;
    } else if (token == "edge_right_wheel") {
        mask |= GestureTriggerMask::EdgeRightWheel;
    } else if (token == "edge_top_middle_click") {
        mask |= GestureTriggerMask::EdgeTopMiddleClick;
    } else if (token == "edge_bottom_middle_click") {
        mask |= GestureTriggerMask::EdgeBottomMiddleClick;
    } else if (token == "edge_left_middle_click") {
        mask |= GestureTriggerMask::EdgeLeftMiddleClick;
    } else if (token == "edge_right_middle_click") {
        mask |= GestureTriggerMask::EdgeRightMiddleClick;
    }
}

ScreenRecordOptions parseScreenRecordOptions(const nlohmann::json& params) {
    ScreenRecordOptions opts{};
    if (!params.is_object()) {
        return opts;
    }

    if (params.contains("allowedTriggers") && !params["allowedTriggers"].is_null()) {
        const auto& triggers = params["allowedTriggers"];
        if (triggers.is_array() && !triggers.empty()) {
            uint32_t mask = GestureTriggerMask::None;
            bool allowButtonWheel = false;
            for (const auto& item : triggers) {
                if (item.is_string()) {
                    applyAllowedScreenRecordToken(item.get<std::string>(), mask, allowButtonWheel);
                }
            }
            if (mask != GestureTriggerMask::None || allowButtonWheel) {
                opts.allowedTriggerMask = (mask != GestureTriggerMask::None)
                    ? mask
                    : ScreenRecordOptions::kDefaultAllowedTriggerMask;
                opts.allowButtonWheel = allowButtonWheel;
            }
        } else if (triggers.is_object() && !triggers.empty()) {
            uint32_t mask = GestureTriggerMask::None;
            bool allowButtonWheel = false;
            for (const auto& [k, v] : triggers.items()) {
                if (v.is_boolean() && v.get<bool>()) {
                    applyAllowedScreenRecordToken(k, mask, allowButtonWheel);
                }
            }
            if (mask != GestureTriggerMask::None || allowButtonWheel) {
                opts.allowedTriggerMask = (mask != GestureTriggerMask::None)
                    ? mask
                    : ScreenRecordOptions::kDefaultAllowedTriggerMask;
                opts.allowButtonWheel = allowButtonWheel;
            }
        } else if (triggers.is_string()) {
            const auto token = triggers.get<std::string>();
            if (!token.empty()) {
                uint32_t mask = GestureTriggerMask::None;
                bool allowButtonWheel = false;
                applyAllowedScreenRecordToken(token, mask, allowButtonWheel);
                if (mask != GestureTriggerMask::None || allowButtonWheel) {
                    opts.allowedTriggerMask = (mask != GestureTriggerMask::None)
                        ? mask
                        : ScreenRecordOptions::kDefaultAllowedTriggerMask;
                    opts.allowButtonWheel = allowButtonWheel;
                }
            }
        }
    }

    if (params.contains("timeoutMs") && params["timeoutMs"].is_number_integer()) {
        opts.timeoutMs = std::clamp(params["timeoutMs"].get<int>(), 5000, 120000);
    }

    if (params.contains("hintText") && params["hintText"].is_string()) {
        std::string sanitized;
        const std::string raw = params["hintText"].get<std::string>();
        sanitized.reserve((std::min<size_t>)(raw.size(), 160));
        for (unsigned char ch : raw) {
            if (ch < 0x20 || ch == 0x7F) continue;
            sanitized.push_back(static_cast<char>(ch));
            if (sanitized.size() >= 160) break;
        }
        opts.hintText = std::move(sanitized);
    }

    return opts;
}

nlohmann::json screenRecordResultToJson(const ScreenRecordResult& res) {
    return {
        {"code", res.code},
        {"bareCode", res.bareCode},
        {"edge", res.edge},
        {"triggerButton", res.triggerButton},
        {"hasCtrl", res.hasCtrl},
        {"hasAlt", res.hasAlt},
        {"hasShift", res.hasShift},
        {"isWheel", res.isWheel},
        {"isClick", res.isClick},
        {"label", res.label}
    };
}

}  // namespace

class GesturePlugin : public tools3000::core::IPlugin {
public:
    const char* getName() const override { return "Gesture"; }
    const char* getVersion() const override { return tools3000::version::string(); }

    bool initialize() override {
        LOG_INFO("GesturePlugin: 初始化手势引擎");

        // 注册手势插件专属内置命令处理器与手势 OSD/目标窗口钩子（其余宿主级命令由主程序统一维护，避免插件停用连坐）
        using tools3000::gesture::BuiltinCommand;
        auto& commandBus = tools3000::core::BuiltinCommandBus::instance();
        commandBus.registerHandler(BuiltinCommand::PauseGestures, []() {
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                auto& engine = tools3000::gesture::GestureEngine::instance();
                engine.setPaused(!engine.isPaused());
            });
        });
        commandBus.registerContextHandler(
            BuiltinCommand::DisableGesturesForCurrentApp,
            [](const tools3000::core::CommandExecutionContext& ctx) {
                HWND targetHwnd = static_cast<HWND>(ctx.targetWindow);
                if (!targetHwnd || !IsWindow(targetHwnd)) {
                    targetHwnd = GetForegroundWindow();
                }
                auto& engine = tools3000::gesture::GestureEngine::instance();
                const auto res = engine.disableGesturesForWindowApp(targetHwnd);
                using Status = tools3000::gesture::GestureEngine::QuickDisableAppResult::Status;
                auto& bus = tools3000::core::BuiltinCommandBus::instance();
                switch (res.status) {
                    case Status::Added:
                    case Status::Updated: {
                        const auto rulesJson = engine.scopeRules().toJson();
                        tools3000::core::MessageBridge::instance().pushEvent("gesture.scopeRulesChanged", rulesJson);
                        tools3000::core::MessageBridge::instance().pushEvent("gesture:scopeRulesChanged", rulesJson);
                        bus.emitFeedbackToast(
                            tools3000::core::UiI18n::trFmtUtf8(
                                "已将 {0} 加入手势免打扰",
                                "Added {0} to gesture do-not-disturb",
                                {res.processName}),
                            1500);
                        break;
                    }
                    case Status::AlreadyDisabled:
                        bus.emitFeedbackToast(
                            tools3000::core::UiI18n::trFmtUtf8(
                                "{0} 已在手势免打扰列表中",
                                "{0} is already in gesture do-not-disturb",
                                {res.processName}),
                            1200);
                        break;
                    case Status::ProtectedWindow:
                        bus.emitFeedbackToast(
                            tools3000::core::UiI18n::trUtf8(
                                "当前系统窗口不可加入手势免打扰",
                                "System shell window cannot be added to gesture blacklist"),
                            1200);
                        break;
                    default:
                        bus.emitFeedbackToast(
                            tools3000::core::UiI18n::trUtf8(
                                "未能识别当前应用窗口",
                                "Failed to identify current application window"),
                            1200);
                        break;
                }
            });
        commandBus.reloadVolumeFeedbackSoundFromConfig();
        commandBus.reloadCloseTabFallbackPolicyFromConfig();
        commandBus.setFeedbackToastSink([](const std::string& textUtf8, int durationMs) -> bool {
            if (tools3000::gesture::GestureTrailOverlay::instance().isInitialized()) {
                tools3000::gesture::GestureTrailOverlay::instance().showStandaloneToast(textUtf8, durationMs);
                return true;
            }
            return false;
        });
        commandBus.setGestureExecutionHooks(
            [](uint8_t modifiers, uint16_t vk, void* targetWindow) {
                tools3000::gesture::KeyStroke ks;
                ks.modifiers = modifiers;
                ks.virtualKey = vk;
                ks.send(targetWindow);
            },
            [](void* candidate) -> void* {
                HWND hwnd = static_cast<HWND>(tools3000::gesture::resolveGestureKeyTarget(
                    candidate, GetForegroundWindow(), nullptr));
                if (hwnd) return hwnd;
                POINT pt{};
                GetCursorPos(&pt);
                hwnd = static_cast<HWND>(tools3000::gesture::windowFromPointSkippingGestureOverlay(pt.x, pt.y));
                return tools3000::gesture::resolveGestureKeyTarget(hwnd, nullptr, nullptr);
            });

        // 会话级临时暂停回调：仅向前端与托盘广播最新状态，绝不篡改持久化 /gesture/enabled 主开关
        auto& gestureEngine = tools3000::gesture::GestureEngine::instance();
        gestureEngine.setPauseChangedCallback([](bool paused) -> bool {
            auto& engine = tools3000::gesture::GestureEngine::instance();
            const bool enabled = engine.isEnabled();
            const bool active = enabled && !paused;
            const nlohmann::json payload = {
                {"paused", paused},
                {"enabled", enabled},
                {"active", active},
                {"ignoreNext", engine.isIgnoreNext()},
                {"pauseRemainingSec", engine.pauseRemainingSec()}
            };
            tools3000::core::MessageBridge::instance().pushEvent("gesture.stateChanged", payload);
            tools3000::core::MessageBridge::instance().pushEvent("gesture:stateChanged", payload);
            return true;
        });

        // 注册 IPC 处理器
        
        auto& mb = tools3000::core::MessageBridge::instance();
        auto& bus = tools3000::core::EventBus::instance();

        m_pauseSubscription = bus.subscribe<tools3000::core::ActionToggleGesturePauseEvent>([](const tools3000::core::ActionToggleGesturePauseEvent&) {
            auto& engine = tools3000::gesture::GestureEngine::instance();
            engine.setPaused(!engine.isPaused());
        });
        m_cancelSubscription = bus.subscribe<tools3000::core::CancelTransientUiEvent>([](const tools3000::core::CancelTransientUiEvent&) {
            auto& engine = tools3000::gesture::GestureEngine::instance();
            if (engine.isScreenRecording()) {
                engine.cancelScreenRecord("escape");
                return;
            }
            // 仅当真实中止了正在绘制中的手势时才刷清可能残留的修饰键，绝不在普通空闲态按 Esc 时误发 SendInput(KEYUP) 破坏系统组合键 (Issue #38)
            if (engine.cancelActiveGesture()) {
                tools3000::core::WinUtils::emergencyFlushInputState();
            }
        });
        m_sessionSubscription = bus.subscribe<tools3000::core::SystemSessionChangedEvent>([](const tools3000::core::SystemSessionChangedEvent& ev) {
            const auto outcome = tools3000::core::SystemPowerPolicy::handleSessionChangedIsolation(
                ev.sessionEvent,
                []() {
                    auto& engine = tools3000::gesture::GestureEngine::instance();
                    const bool hadPendingHook = tools3000::gesture::MouseHook::instance().hasPendingTriggerState();
                    const bool cancelledRecord = engine.cancelScreenRecord("cancelled");
                    const bool cancelledGesture = engine.cancelActiveGesture();
                    tools3000::gesture::MouseHook::instance().resetTriggerState();
                    return hadPendingHook || cancelledRecord || cancelledGesture;
                },
                []() {
                    tools3000::core::WinUtils::emergencyFlushInputState();
                });
            if (outcome.handled) {
                LOG_INFO("GesturePlugin: isolated input state on session transition (event=0x{:X}, flushed={})",
                         ev.sessionEvent, outcome.emergencyFlushed);
            }
        });
        m_powerSubscription = bus.subscribe<tools3000::core::SystemPowerChangedEvent>([](const tools3000::core::SystemPowerChangedEvent& ev) {
            const auto outcome = tools3000::core::SystemPowerPolicy::handlePowerChangedIsolation(
                ev.powerEvent,
                []() {
                    auto& engine = tools3000::gesture::GestureEngine::instance();
                    const bool hadPendingHook = tools3000::gesture::MouseHook::instance().hasPendingTriggerState();
                    const bool cancelledRecord = engine.cancelScreenRecord("cancelled");
                    const bool cancelledGesture = engine.cancelActiveGesture();
                    tools3000::gesture::MouseHook::instance().resetTriggerState();
                    return hadPendingHook || cancelledRecord || cancelledGesture;
                },
                []() {
                    tools3000::core::WinUtils::emergencyFlushInputState();
                });
            if (outcome.handled) {
                LOG_INFO("GesturePlugin: isolated input state on power transition (event=0x{:X}, flushed={})",
                         ev.powerEvent, outcome.emergencyFlushed);
            }
        });
        m_themeSubscription = bus.subscribe<tools3000::core::ThemeChangedEvent>([](const tools3000::core::ThemeChangedEvent&) {
            tools3000::gesture::GestureTrailOverlay::instance().reloadThemeColors();
            tools3000::gesture::HotZoneIndicatorOverlay::instance().reloadThemeColors();
        });
        m_configSyncSubscription = bus.subscribe<tools3000::core::ConfigChangedEvent>([](const tools3000::core::ConfigChangedEvent& ev) {
            if (ev.key != "/") {
                return;
            }
            auto& ge = tools3000::gesture::GestureEngine::instance();
            ge.loadFromConfig();
            auto& cfg = tools3000::core::ConfigManager::instance();
            cfg.flush();
            tools3000::core::MouseHook::instance().setInjectedMousePolicy(
                tools3000::core::MouseHook::parseInjectedMousePolicy(
                    cfg.get<std::string>("/gesture/injectedMousePolicy", "auto")));
            auto& hce = tools3000::gesture::HotCornerEngine::instance();
            loadHotCornerStateFromConfig(hce);
            if (hce.isEnabled()) {
                hce.start();
            } else {
                hce.stop();
            }
            tools3000::core::HotkeyManager::instance().setHotkeyFeatureEnabled("Pause Gestures", ge.isEnabled());
            if (ge.isEnabled()) {
                if (!ge.isRunning()) {
                    (void)ge.start();
                }
            } else if (ge.isRunning()) {
                ge.stop();
            }
            tools3000::core::EventBus::instance().publish(
                tools3000::core::GesturePauseChangedEvent{!ge.isEnabled() || ge.isPaused()});
            LOG_INFO("GesturePlugin: reloaded gesture profiles and migrations after config sync (source={})", ev.newValue);
        });
        
        mb.registerHandler("gesture.togglePause", [](const nlohmann::json&) -> nlohmann::json {
            auto& engine = tools3000::gesture::GestureEngine::instance();
            if (!engine.isEnabled()) {
                return {{"success", true}, {"paused", false}, {"enabled", false}, {"active", false}};
            }
            const bool success = engine.setPaused(!engine.isPaused());
            return {{"success", success}, {"paused", engine.isPaused()},
                    {"enabled", engine.isEnabled()},
                    {"active", engine.isEnabled() && !engine.isPaused()}};
        });

        auto& hotkeys = tools3000::core::HotkeyManager::instance();
        hotkeys.registerHotkey("Pause Gestures", configuredHotkey("Pause Gestures", {tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, 'W'}), []() {
            auto& engine = tools3000::gesture::GestureEngine::instance();
            if (!engine.isEnabled()) return;
            engine.setPaused(!engine.isPaused());
        });

        mb.registerHandler("gesture.getProfiles", [](const nlohmann::json&) -> nlohmann::json {
            auto& engine = tools3000::gesture::GestureEngine::instance();
            nlohmann::json result = nlohmann::json::array();
            for (const auto& profile : engine.getProfiles()) result.push_back(profile.toJson());
            return result;
        });

        auto buildGestureStateJson = [](const nlohmann::json&) -> nlohmann::json {
            auto& engine = tools3000::gesture::GestureEngine::instance();
            engine.checkTimedPauseExpiry();
            auto& config = tools3000::core::ConfigManager::instance();
            nlohmann::json proPresets = nlohmann::json::array();
            for (const auto& preset : tools3000::gesture::kProRightClickAppPresets) {
                proPresets.push_back({
                    {"processName", std::string(preset.processName)},
                    {"displayName", std::string(preset.displayName)},
                    {"category", std::string(preset.category)}
                });
            }
            auto& coreMouseHook = tools3000::core::MouseHook::instance();
            const std::string injectedMousePolicy =
                tools3000::core::MouseHook::injectedMousePolicyToString(
                    tools3000::core::MouseHook::parseInjectedMousePolicy(
                        config.get<std::string>("/gesture/injectedMousePolicy", "auto")));
            return {
                {"paused", engine.isPaused()},
                {"enabled", engine.isEnabled()},
                {"active", engine.isEnabled() && !engine.isPaused()},
                {"ignoreNext", engine.isIgnoreNext()},
                {"pauseRemainingSec", engine.pauseRemainingSec()},
                {"screenRecording", engine.isScreenRecording()},
                {"triggerButton", engine.triggerButton()},
                {"trailVisible", engine.trailVisible()},
                {"trailFadeEnabled", engine.trailFadeEnabled()},
                {"showActionHint", engine.showActionHint()},
                {"autoBypassFullscreen", engine.autoBypassFullscreen()},
                {"loopVirtualDesktop", engine.loopVirtualDesktop()},
                {"autoBypassProRightClickApps", engine.autoBypassProRightClickApps()},
                {"proRightClickPresetApps", std::move(proPresets)},
                {"injectedMousePolicy", injectedMousePolicy},
                {"detectedVirtualOrRemoteEnv", coreMouseHook.isVirtualOrRemoteEnvironment()},
                {"enableScribbleCancel", config.get<bool>("/gesture/enableScribbleCancel", true)},
                {"pauseCancelEnabled", engine.pauseCancelEnabled()},
                {"pauseCancelMs", engine.pauseCancelMs()},
                {"targetMode", engine.targetMode()},
                {"initialTimeoutMs", engine.initialTimeoutMs()},
                {"minSegmentDistance", engine.minSegmentDistance()},
                {"shapeMatchThreshold", engine.shapeMatchThreshold()},
                {"enableRockerGestures", engine.enableRockerGestures()},
                {"bypassModifier", engine.bypassModifier()},
                {"hudPosition", engine.hudPosition()},
                {"closeTabFallbackPolicy", engine.closeTabFallbackPolicy()},
                {"trailColorMode", config.get<std::string>("/gesture/trailColorMode", "auto")},
                {"trailColor", config.get<std::string>("/gesture/trailColor", "#3B82F6")},
                {"trailWidth", config.get<float>("/gesture/trailWidth", 2.5f)},
                {"trailOutlineWidth", config.get<float>("/gesture/trailOutlineWidth", 1.5f)},
                {"webSearchEngine", config.get<std::string>("/gesture/webSearchEngine", "bing")},
                {"replaceSimilarTracks", config.get<bool>("/gesture/replaceSimilarTracks", true)},
                {"volumeFeedbackSound", config.get<bool>("/general/volumeFeedbackSound", false)},
                {"elevated", tools3000::core::WinUtils::isCurrentProcessElevated()},
                {"runAsAdmin", config.get<bool>("/general/runAsAdmin", true)}
            };
        };
        mb.registerHandler("gesture.getState", buildGestureStateJson);
        mb.registerHandler("gesture.getSettings", buildGestureStateJson);
        mb.registerHandler("gesture.getStatus", buildGestureStateJson);

        mb.registerHandler("gesture.pauseForMinutes", [](const nlohmann::json& params) -> nlohmann::json {
            auto& engine = tools3000::gesture::GestureEngine::instance();
            int minutes = 0;
            if (params.is_object() && params.contains("minutes")) {
                if (!params["minutes"].is_number_integer()) {
                    return {{"success", false}, {"error", "minutes must be an integer"}};
                }
                minutes = params["minutes"].get<int>();
            }
            const bool ok = engine.pauseForMinutes(minutes);
            const nlohmann::json statePayload = {
                {"paused", engine.isPaused()},
                {"enabled", engine.isEnabled()},
                {"active", engine.isEnabled() && !engine.isPaused()},
                {"ignoreNext", engine.isIgnoreNext()},
                {"pauseRemainingSec", engine.pauseRemainingSec()}
            };
            tools3000::core::MessageBridge::instance().pushEvent("gesture.stateChanged", statePayload);
            tools3000::core::MessageBridge::instance().pushEvent("gesture:stateChanged", statePayload);
            return {
                {"success", ok},
                {"paused", engine.isPaused()},
                {"enabled", engine.isEnabled()},
                {"active", engine.isEnabled() && !engine.isPaused()},
                {"ignoreNext", engine.isIgnoreNext()},
                {"pauseRemainingSec", engine.pauseRemainingSec()}
            };
        });

        mb.registerHandler("gesture.ignoreNext", [](const nlohmann::json& params) -> nlohmann::json {
            auto& engine = tools3000::gesture::GestureEngine::instance();
            bool ignore = true;
            if (params.is_object() && params.contains("enabled")) {
                if (!params["enabled"].is_boolean()) {
                    return {{"success", false}, {"error", "enabled must be boolean"}};
                }
                ignore = params["enabled"].get<bool>();
            }
            engine.setIgnoreNext(ignore);
            const nlohmann::json statePayload = {
                {"paused", engine.isPaused()},
                {"enabled", engine.isEnabled()},
                {"active", engine.isEnabled() && !engine.isPaused()},
                {"ignoreNext", engine.isIgnoreNext()},
                {"pauseRemainingSec", engine.pauseRemainingSec()}
            };
            tools3000::core::MessageBridge::instance().pushEvent("gesture.stateChanged", statePayload);
            tools3000::core::MessageBridge::instance().pushEvent("gesture:stateChanged", statePayload);
            return {
                {"success", true},
                {"ignoreNext", engine.isIgnoreNext()},
                {"paused", engine.isPaused()},
                {"pauseRemainingSec", engine.pauseRemainingSec()}
            };
        });

        mb.registerHandler("gesture.exportProfile", [](const nlohmann::json& params) -> nlohmann::json {
            auto& engine = tools3000::gesture::GestureEngine::instance();
            std::string profileId;
            if (params.is_object() && params.contains("profileId")) {
                if (!params["profileId"].is_string()) {
                    return {{"success", false}, {"error", "profileId must be a string"}, {"cancelled", false}, {"profileCount", 0}};
                }
                profileId = params["profileId"].get<std::string>();
            }

            const nlohmann::json pkg = engine.exportProfilePackageJson(profileId);
            if (!pkg.is_object() || !pkg.contains("profiles") || !pkg["profiles"].is_array() || pkg["profiles"].empty()) {
                return {{"success", false}, {"error", "profile not found"}, {"path", ""}, {"cancelled", false}, {"profileCount", 0}};
            }
            const int profileCount = static_cast<int>(pkg["profiles"].size());

            tools3000::core::FileDialogRequest req{};
            req.mode = tools3000::core::FileDialogMode::SaveFile;
            req.title = tools3000::core::UiI18n::trW(L"导出手势配置包", L"Export Gesture Profile Package");
            req.defaultExtension = L"t3kgesture.json";
            std::wstring defaultFile = L"tools3000-gestures.t3kgesture.json";
            if (!profileId.empty() && profileId != "all" && profileId != "*") {
                std::string safeName;
                safeName.reserve(profileId.size());
                for (unsigned char ch : profileId) {
                    if (std::isalnum(ch) || ch == '_' || ch == '-') {
                        safeName.push_back(static_cast<char>(ch));
                    }
                }
                if (!safeName.empty()) {
                    defaultFile = tools3000::core::WinUtils::utf8ToWstring("gesture-" + safeName + ".t3kgesture.json");
                }
            }
            req.defaultFileName = defaultFile;
            req.filters = {
                {L"Tools3000 Gesture Package (*.t3kgesture.json)", L"*.t3kgesture.json"},
                {L"JSON Files (*.json)", L"*.json"}
            };

            const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
            if (!dlgRes.accepted || dlgRes.selectedPath.empty()) {
                return {{"success", true}, {"path", ""}, {"cancelled", true}, {"profileCount", 0}};
            }

            std::filesystem::path targetPath = dlgRes.selectedPath;
            const std::wstring lowerName = tools3000::core::WinUtils::toLower(targetPath.filename().wstring());
            if (!lowerName.ends_with(L".t3kgesture.json") && !lowerName.ends_with(L".json")) {
                targetPath += L".t3kgesture.json";
            }

            const std::string payload = pkg.dump(2);
            if (!tools3000::core::WinUtils::atomicWriteFileWithFlush(targetPath.wstring(), payload)) {
                return {
                    {"success", false},
                    {"error", "failed to write gesture package file"},
                    {"path", tools3000::core::WinUtils::pathToUtf8(targetPath)},
                    {"cancelled", false},
                    {"profileCount", 0}
                };
            }
            return {
                {"success", true},
                {"path", tools3000::core::WinUtils::pathToUtf8(targetPath)},
                {"cancelled", false},
                {"profileCount", profileCount}
            };
        });

        mb.registerHandler("gesture.importProfile", [](const nlohmann::json& params) -> nlohmann::json {
            auto& engine = tools3000::gesture::GestureEngine::instance();
            std::string mode = "merge";
            if (params.is_object() && params.contains("mode")) {
                if (!params["mode"].is_string()) {
                    return {{"success", false}, {"error", "mode must be a string"}, {"importedProfiles", 0}, {"importedMappings", 0}, {"cancelled", false}};
                }
                mode = params["mode"].get<std::string>();
            }
            if (mode != "merge" && mode != "replace") {
                return {{"success", false}, {"error", "invalid mode: expected merge or replace"}, {"importedProfiles", 0}, {"importedMappings", 0}, {"cancelled", false}};
            }

            tools3000::core::FileDialogRequest req{};
            req.mode = tools3000::core::FileDialogMode::OpenFile;
            req.title = tools3000::core::UiI18n::trW(L"导入手势配置包", L"Import Gesture Profile Package");
            req.filters = {
                {L"Tools3000 Gesture Package (*.t3kgesture.json;*.json)", L"*.t3kgesture.json;*.json"},
                {L"All Files (*.*)", L"*.*"}
            };

            const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
            if (!dlgRes.accepted || dlgRes.selectedPath.empty()) {
                return {{"success", true}, {"importedProfiles", 0}, {"importedMappings", 0}, {"cancelled", true}};
            }

            std::error_code ec;
            const auto fileSize = std::filesystem::file_size(dlgRes.selectedPath, ec);
            if (ec || fileSize == 0 || fileSize > 16ULL * 1024ULL * 1024ULL) {
                return {{"success", false}, {"error", "invalid or oversized gesture package file"}, {"importedProfiles", 0}, {"importedMappings", 0}, {"cancelled", false}};
            }

            std::ifstream in(dlgRes.selectedPath, std::ios::binary);
            if (!in.is_open()) {
                return {{"success", false}, {"error", "failed to open gesture package file"}, {"importedProfiles", 0}, {"importedMappings", 0}, {"cancelled", false}};
            }
            std::string content(static_cast<size_t>(fileSize), '\0');
            in.read(content.data(), static_cast<std::streamsize>(fileSize));
            if (!in) {
                return {{"success", false}, {"error", "failed to read gesture package file"}, {"importedProfiles", 0}, {"importedMappings", 0}, {"cancelled", false}};
            }
            if (content.size() >= 3 &&
                static_cast<unsigned char>(content[0]) == 0xEF &&
                static_cast<unsigned char>(content[1]) == 0xBB &&
                static_cast<unsigned char>(content[2]) == 0xBF) {
                content.erase(0, 3);
            }

            const nlohmann::json parsed = nlohmann::json::parse(content, nullptr, false);
            if (parsed.is_discarded()) {
                return {{"success", false}, {"error", "malformed JSON in gesture package"}, {"importedProfiles", 0}, {"importedMappings", 0}, {"cancelled", false}};
            }

            const auto importRes = engine.importProfilePackageJson(parsed, mode, true);
            if (!importRes.success) {
                return {
                    {"success", false},
                    {"error", importRes.error},
                    {"importedProfiles", 0},
                    {"importedMappings", 0},
                    {"cancelled", false}
                };
            }

            const nlohmann::json changedPayload = {
                {"mode", mode},
                {"importedProfiles", importRes.importedProfiles},
                {"importedMappings", importRes.importedMappings}
            };
            tools3000::core::MessageBridge::instance().pushEvent("gesture:configChanged", changedPayload);
            tools3000::core::MessageBridge::instance().pushEvent("gesture.configChanged", changedPayload);
            return {
                {"success", true},
                {"importedProfiles", importRes.importedProfiles},
                {"importedMappings", importRes.importedMappings},
                {"cancelled", false}
            };
        });

        mb.registerHandler("gesture.listShapes", [](const nlohmann::json&) -> nlohmann::json {
            auto& engine = tools3000::gesture::GestureEngine::instance();
            nlohmann::json builtinArr = nlohmann::json::array();
            nlohmann::json allArr = nlohmann::json::array();
            for (const auto& spec : tools3000::gesture::getBuiltinGestureShapes()) {
                nlohmann::json item = tools3000::gesture::builtinGestureShapeToJson(spec);
                builtinArr.push_back(item);
                allArr.push_back(std::move(item));
            }
            nlohmann::json customArr = nlohmann::json::array();
            for (const auto& shape : engine.getCustomShapes()) {
                nlohmann::json item = tools3000::gesture::customGestureShapeToJson(shape);
                customArr.push_back(item);
                allArr.push_back(std::move(item));
            }
            return {
                {"success", true},
                {"builtin", std::move(builtinArr)},
                {"custom", std::move(customArr)},
                {"shapes", std::move(allArr)}
            };
        });

        mb.registerHandler("gesture.saveCustomShape", [](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object() || !params.contains("name") || !params["name"].is_string() ||
                !params.contains("points") || !params["points"].is_array()) {
                return {{"success", false}, {"error", "name and points array are required"}};
            }
            const std::string name = params["name"].get<std::string>();
            const std::string idOverride = (params.contains("id") && params["id"].is_string())
                ? params["id"].get<std::string>()
                : std::string{};
            const auto rawPts = tools3000::gesture::parseRawShapePointsJson(params["points"]);
            if (rawPts.size() < 4) {
                return {{"success", false}, {"error", "at least 4 valid points are required"}};
            }
            auto& engine = tools3000::gesture::GestureEngine::instance();
            const auto saved = engine.saveCustomShape(name, rawPts, idOverride, true);
            if (!saved) {
                return {{"success", false}, {"error", "failed to save custom shape"}};
            }
            const nlohmann::json shapeJson = tools3000::gesture::customGestureShapeToJson(*saved);
            tools3000::core::MessageBridge::instance().pushEvent("gesture.shapesChanged", shapeJson);
            tools3000::core::MessageBridge::instance().pushEvent("gesture:shapesChanged", shapeJson);
            return {
                {"success", true},
                {"code", tools3000::gesture::formatShapeGestureCode(saved->id)},
                {"shape", shapeJson}
            };
        });

        mb.registerHandler("gesture.deleteCustomShape", [](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object() || !params.contains("id") || !params["id"].is_string()) {
                return {{"success", false}, {"error", "id is required"}};
            }
            const std::string rawId = params["id"].get<std::string>();
            const std::string normId = tools3000::gesture::sanitizeCustomShapeId(rawId);
            auto& engine = tools3000::gesture::GestureEngine::instance();
            if (!engine.deleteCustomShape(normId, true)) {
                return {{"success", false}, {"error", "custom shape not found or persist failed"}};
            }
            const nlohmann::json payload = {{"deletedId", normId}};
            tools3000::core::MessageBridge::instance().pushEvent("gesture.shapesChanged", payload);
            tools3000::core::MessageBridge::instance().pushEvent("gesture:shapesChanged", payload);
            return {{"success", true}, {"deletedId", normId}};
        });

        mb.registerHandler("gesture.testRecognize", [](const nlohmann::json& params) -> nlohmann::json {
            auto& engine = tools3000::gesture::GestureEngine::instance();
            std::string code;
            std::string profileId = "default";
            if (params.is_object()) {
                if (params.contains("code") && params["code"].is_string()) {
                    code = params["code"].get<std::string>();
                }
                if (params.contains("profileId") && params["profileId"].is_string()) {
                    profileId = params["profileId"].get<std::string>();
                }
            }
            const auto res = engine.testRecognizeCode(code, profileId);
            return {
                {"matched", res.matched},
                {"actionName", res.actionName},
                {"actionType", res.actionType},
                {"profileName", res.profileName},
                {"isDisabled", res.isDisabled}
            };
        });

        mb.registerHandler("gesture.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
            auto& engine = tools3000::gesture::GestureEngine::instance();
            auto& config = tools3000::core::ConfigManager::instance();
            if (!params.is_object() || params.empty()) {
                return {{"success", false}, {"error", "no gesture settings supplied"}};
            }
            static const std::unordered_set<std::string> allowed = {
                "enabled", "paused", "moduleToggle", "triggerButton", "trailVisible",
                "trailFadeEnabled", "showActionHint", "autoBypassFullscreen",
                "loopVirtualDesktop",
                "autoBypassProRightClickApps",
                "injectedMousePolicy",
                "targetMode", "initialTimeoutMs", "minSegmentDistance",
                "shapeMatchThreshold",
                "enableRockerGestures", "bypassModifier", "hudPosition",
                "closeTabFallbackPolicy",
                "pauseCancelEnabled", "pauseCancelMs",
                "trailColorMode", "trailColor", "trailWidth", "trailOutlineWidth",
                "enableScribbleCancel", "webSearchEngine", "replaceSimilarTracks",
                "volumeFeedbackSound"
            };
            for (const auto& [key, value] : params.items()) {
                if (!allowed.contains(key)) {
                    return {{"success", false}, {"error", "unsupported setting: " + key}};
                }
            }
            if ((params.contains("enabled") && !params["enabled"].is_boolean()) ||
                (params.contains("paused") && !params["paused"].is_boolean()) ||
                (params.contains("moduleToggle") && !params["moduleToggle"].is_boolean()) ||
                (params.contains("trailVisible") && !params["trailVisible"].is_boolean()) ||
                (params.contains("trailFadeEnabled") && !params["trailFadeEnabled"].is_boolean()) ||
                (params.contains("showActionHint") && !params["showActionHint"].is_boolean()) ||
                (params.contains("autoBypassFullscreen") && !params["autoBypassFullscreen"].is_boolean()) ||
                (params.contains("loopVirtualDesktop") && !params["loopVirtualDesktop"].is_boolean()) ||
                (params.contains("autoBypassProRightClickApps") && !params["autoBypassProRightClickApps"].is_boolean()) ||
                (params.contains("enableScribbleCancel") && !params["enableScribbleCancel"].is_boolean()) ||
                (params.contains("enableRockerGestures") && !params["enableRockerGestures"].is_boolean()) ||
                (params.contains("replaceSimilarTracks") && !params["replaceSimilarTracks"].is_boolean()) ||
                (params.contains("volumeFeedbackSound") && !params["volumeFeedbackSound"].is_boolean()) ||
                (params.contains("pauseCancelEnabled") && !params["pauseCancelEnabled"].is_boolean()) ||
                (params.contains("pauseCancelMs") && !params["pauseCancelMs"].is_number_integer()) ||
                (params.contains("targetMode") && !params["targetMode"].is_string()) ||
                (params.contains("bypassModifier") && !params["bypassModifier"].is_string()) ||
                (params.contains("hudPosition") && !params["hudPosition"].is_string()) ||
                (params.contains("closeTabFallbackPolicy") && !params["closeTabFallbackPolicy"].is_string()) ||
                (params.contains("initialTimeoutMs") && !params["initialTimeoutMs"].is_number_integer()) ||
                (params.contains("minSegmentDistance") && !params["minSegmentDistance"].is_number_integer()) ||
                (params.contains("shapeMatchThreshold") && !params["shapeMatchThreshold"].is_number_integer()) ||
                (params.contains("trailColorMode") && !params["trailColorMode"].is_string()) ||
                (params.contains("trailColor") && !params["trailColor"].is_string()) ||
                (params.contains("trailWidth") && !params["trailWidth"].is_number()) ||
                (params.contains("trailOutlineWidth") && !params["trailOutlineWidth"].is_number()) ||
                (params.contains("webSearchEngine") && !params["webSearchEngine"].is_string()) ||
                (params.contains("injectedMousePolicy") && !params["injectedMousePolicy"].is_string())) {
                return {{"success", false}, {"error", "setting has invalid type"}};
            }
            if (params.contains("enabled") && params.contains("paused") &&
                params["enabled"].get<bool>() == params["paused"].get<bool>()) {
                return {{"success", false}, {"error", "enabled and paused conflict"}};
            }

            std::string trigger = engine.triggerButton();
            if (params.contains("triggerButton")) {
                if (!params["triggerButton"].is_string()) {
                    return {{"success", false}, {"error", "triggerButton must be a string"}};
                }
                trigger = params["triggerButton"].get<std::string>();
                if (trigger != "right" && trigger != "middle" && trigger != "both" &&
                    trigger != "all" && trigger != "x1" && trigger != "x2") {
                    return {{"success", false}, {"error", "invalid triggerButton"}};
                }
            }

            const bool hasEnabledParam = params.contains("enabled");
            const bool hasPausedParam = params.contains("paused");
            const bool moduleToggle = params.value("moduleToggle", false);
            const bool targetEnabled = hasEnabledParam ? params["enabled"].get<bool>() : engine.isEnabled();
            const bool targetPaused = hasPausedParam
                ? params["paused"].get<bool>()
                : (hasEnabledParam ? false : engine.isPaused());
            const bool trailVisible = params.value("trailVisible", engine.trailVisible());
            const bool trailFadeEnabled = params.value("trailFadeEnabled", engine.trailFadeEnabled());
            const bool showActionHint = params.value("showActionHint", engine.showActionHint());
            const bool autoBypassFullscreen = params.value("autoBypassFullscreen", engine.autoBypassFullscreen());
            const bool loopVirtualDesktop = params.value("loopVirtualDesktop", engine.loopVirtualDesktop());
            const bool autoBypassProRightClickApps =
                params.value("autoBypassProRightClickApps", engine.autoBypassProRightClickApps());
            std::string targetMode = params.value("targetMode", engine.targetMode());
            if (targetMode != "underPointer" && targetMode != "foreground") {
                return {{"success", false}, {"error", "invalid targetMode"}};
            }

            const int rawInitialTimeoutMs = params.value("initialTimeoutMs", engine.initialTimeoutMs());
            const int initialTimeoutMs = (rawInitialTimeoutMs <= 0)
                ? 0
                : std::clamp(rawInitialTimeoutMs, 100, 3000);
            const bool pauseCancelEnabled = params.value("pauseCancelEnabled", engine.pauseCancelEnabled());
            const int pauseCancelMs = clampPauseCancelMs(
                params.value("pauseCancelMs", engine.pauseCancelMs()));
            const int minSegmentDistance = std::clamp(
                params.value("minSegmentDistance", engine.minSegmentDistance()), 5, 100);
            const int shapeMatchThreshold = std::clamp(
                params.value("shapeMatchThreshold", engine.shapeMatchThreshold()), 50, 100);
            const bool enableRockerGestures =
                params.value("enableRockerGestures", engine.enableRockerGestures());
            std::string bypassModifier = params.value("bypassModifier", engine.bypassModifier());
            std::transform(bypassModifier.begin(), bypassModifier.end(), bypassModifier.begin(),
                           [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
            if (!isValidBypassModifierString(bypassModifier)) {
                return {{"success", false}, {"error", "invalid bypassModifier"}};
            }
            std::string hudPosition = params.value("hudPosition", engine.hudPosition());
            std::transform(hudPosition.begin(), hudPosition.end(), hudPosition.begin(),
                           [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
            if (!isValidHudPositionString(hudPosition)) {
                return {{"success", false}, {"error", "invalid hudPosition"}};
            }
            std::string closeTabFallbackPolicy = params.value("closeTabFallbackPolicy", engine.closeTabFallbackPolicy());
            std::transform(closeTabFallbackPolicy.begin(), closeTabFallbackPolicy.end(), closeTabFallbackPolicy.begin(),
                           [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
            if (!isValidCloseTabFallbackPolicyString(closeTabFallbackPolicy)) {
                return {{"success", false}, {"error", "invalid closeTabFallbackPolicy"}};
            }

            std::string trailColorMode = params.value("trailColorMode", config.get<std::string>("/gesture/trailColorMode", "auto"));
            if (trailColorMode != "auto" && trailColorMode != "custom") {
                return {{"success", false}, {"error", "invalid trailColorMode"}};
            }
            std::string trailColor = params.value("trailColor", config.get<std::string>("/gesture/trailColor", "#3B82F6"));
            float rawTrailWidth = params.value("trailWidth", config.get<float>("/gesture/trailWidth", 2.5f));
            float trailWidth = std::isfinite(rawTrailWidth) ? std::clamp(rawTrailWidth, 1.0f, 24.0f) : 2.5f;
            float trailOutlineWidth = clampTrailOutlineWidth(
                params.value("trailOutlineWidth", config.get<float>("/gesture/trailOutlineWidth", 1.5f)));
            bool enableScribbleCancel = params.value("enableScribbleCancel", config.get<bool>("/gesture/enableScribbleCancel", true));
            bool replaceSimilarTracks = params.value("replaceSimilarTracks", config.get<bool>("/gesture/replaceSimilarTracks", true));
            std::string webSearchEngine = params.value("webSearchEngine", config.get<std::string>("/gesture/webSearchEngine", "bing"));
            std::transform(webSearchEngine.begin(), webSearchEngine.end(), webSearchEngine.begin(),
                           [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
            if (webSearchEngine != "bing" && webSearchEngine != "google" &&
                webSearchEngine != "baidu" && webSearchEngine != "duckduckgo") {
                return {{"success", false}, {"error", "invalid webSearchEngine"}};
            }
            std::string injectedMousePolicy = params.value(
                "injectedMousePolicy",
                config.get<std::string>("/gesture/injectedMousePolicy", "auto"));
            std::transform(injectedMousePolicy.begin(), injectedMousePolicy.end(), injectedMousePolicy.begin(),
                           [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
            if (injectedMousePolicy != "auto" && injectedMousePolicy != "always" && injectedMousePolicy != "off") {
                return {{"success", false}, {"error", "invalid injectedMousePolicy"}};
            }

            nlohmann::json patch = {
                {"paused", false}, {"enabled", targetEnabled},
                {"triggerButton", trigger}, {"trailVisible", trailVisible},
                {"trailFadeEnabled", trailFadeEnabled},
                {"showActionHint", showActionHint},
                {"autoBypassFullscreen", autoBypassFullscreen},
                {"loopVirtualDesktop", loopVirtualDesktop},
                {"autoBypassProRightClickApps", autoBypassProRightClickApps},
                {"injectedMousePolicy", injectedMousePolicy},
                {"enableScribbleCancel", enableScribbleCancel},
                {"pauseCancelEnabled", pauseCancelEnabled},
                {"pauseCancelMs", pauseCancelMs},
                {"targetMode", targetMode},
                {"initialTimeoutMs", initialTimeoutMs},
                {"minSegmentDistance", minSegmentDistance},
                {"shapeMatchThreshold", shapeMatchThreshold},
                {"enableRockerGestures", enableRockerGestures},
                {"bypassModifier", bypassModifier},
                {"hudPosition", hudPosition},
                {"closeTabFallbackPolicy", closeTabFallbackPolicy},
                {"trailColorMode", trailColorMode},
                {"trailColor", trailColor},
                {"trailWidth", trailWidth},
                {"trailOutlineWidth", trailOutlineWidth},
                {"webSearchEngine", webSearchEngine},
                {"replaceSimilarTracks", replaceSimilarTracks}
            };
            const bool volumeFeedbackSound = params.value(
                "volumeFeedbackSound",
                config.get<bool>("/general/volumeFeedbackSound", false));
            if (params.contains("volumeFeedbackSound")) {
                // RFC 7396 语义安全（Issue #416 审计）：仅更新单个固定布尔标量，不涉及动态键 Map。
                if (!config.mergePatch({{"general", {{"volumeFeedbackSound", volumeFeedbackSound}}}}, "/general")) {
                    return {{"success", false}, {"error", "failed to persist volumeFeedbackSound"}};
                }
                tools3000::core::BuiltinCommandBus::instance().setVolumeFeedbackSoundEnabled(volumeFeedbackSound);
            }
            // RFC 7396 语义安全（Issue #416 审计）：patch 仅包含固定标量设置键，无动态键 Map，
            // 并且刻意保留 /gesture 下的 hotCorners/profiles/customShapes/scopeRules 兄弟节点。
            if (!config.mergePatch({{"gesture", patch}}, "/gesture")) {
                return {{"success", false}, {"error", "failed to persist gesture settings"}};
            }
            engine.setTriggerButton(trigger);
            engine.setTrailVisible(trailVisible);
            engine.setTrailFadeEnabled(trailFadeEnabled);
            engine.setShowActionHint(showActionHint);
            engine.setAutoBypassFullscreen(autoBypassFullscreen);
            engine.setLoopVirtualDesktop(loopVirtualDesktop);
            engine.setAutoBypassProRightClickApps(autoBypassProRightClickApps);
            tools3000::core::MouseHook::instance().setInjectedMousePolicy(
                tools3000::core::MouseHook::parseInjectedMousePolicy(injectedMousePolicy));
            engine.setTargetMode(targetMode);
            engine.setInitialTimeoutMs(initialTimeoutMs);
            engine.setPauseCancelEnabled(pauseCancelEnabled);
            engine.setPauseCancelMs(pauseCancelMs);
            engine.setMinSegmentDistance(minSegmentDistance);
            engine.setShapeMatchThreshold(shapeMatchThreshold);
            engine.setEnableRockerGestures(enableRockerGestures);
            engine.setBypassModifier(bypassModifier);
            engine.setHudPosition(hudPosition);
            engine.setCloseTabFallbackPolicy(closeTabFallbackPolicy);
            tools3000::gesture::RecognizerConfig recConfig = engine.recognizerConfig();
            recConfig.minSegmentDistance = engine.minSegmentDistance();
            recConfig.enableScribbleCancel = enableScribbleCancel;
            engine.setRecognizerConfig(recConfig);
            tools3000::gesture::GestureTrailOverlay::instance().reloadThemeColors();

            bool stateApplied = true;
            if (hasEnabledParam) {
                const bool prevEnabled = engine.isEnabled();
                stateApplied = engine.setEnabled(targetEnabled, true);
                if (stateApplied) {
                    if (moduleToggle) {
                        // 模块级总开关热停/热启同步控制触发角运行时，但不改写 /gesture/hotCorners/enabled 持久配置
                        auto& hce = tools3000::gesture::HotCornerEngine::instance();
                        if (!targetEnabled) {
                            hce.stop();
                        } else if (hce.isEnabled()) {
                            hce.start();
                        }
                    }
                    tools3000::core::HotkeyManager::instance().setHotkeyFeatureEnabled("Pause Gestures", targetEnabled);
                    if (targetEnabled && hasPausedParam && targetPaused) {
                        stateApplied = engine.setPaused(true);
                    }
                    const nlohmann::json statePayload = {
                        {"enabled", engine.isEnabled()},
                        {"paused", engine.isPaused()},
                        {"active", engine.isEnabled() && !engine.isPaused()}
                    };
                    tools3000::core::MessageBridge::instance().pushEvent("gesture.stateChanged", statePayload);
                    tools3000::core::MessageBridge::instance().pushEvent("gesture:stateChanged", statePayload);
                    if (prevEnabled != targetEnabled) {
                        tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {
                            {"source", "gesture"},
                            {"enabled", targetEnabled}
                        });
                        if (!targetEnabled) {
                            tools3000::core::WinUtils::trimWorkingSet();
                        }
                    }
                }
            } else if (hasPausedParam && engine.isEnabled()) {
                stateApplied = engine.setPaused(targetPaused);
            }
            return {
                {"success", stateApplied},
                {"paused", engine.isPaused()},
                {"enabled", engine.isEnabled()},
                {"active", engine.isEnabled() && !engine.isPaused()},
                {"ignoreNext", engine.isIgnoreNext()},
                {"pauseRemainingSec", engine.pauseRemainingSec()},
                {"screenRecording", engine.isScreenRecording()},
                {"triggerButton", engine.triggerButton()},
                {"trailVisible", engine.trailVisible()},
                {"trailFadeEnabled", engine.trailFadeEnabled()},
                {"showActionHint", engine.showActionHint()},
                {"autoBypassFullscreen", engine.autoBypassFullscreen()},
                {"loopVirtualDesktop", engine.loopVirtualDesktop()},
                {"autoBypassProRightClickApps", engine.autoBypassProRightClickApps()},
                {"injectedMousePolicy", injectedMousePolicy},
                {"detectedVirtualOrRemoteEnv", tools3000::core::MouseHook::instance().isVirtualOrRemoteEnvironment()},
                {"enableScribbleCancel", enableScribbleCancel},
                {"pauseCancelEnabled", engine.pauseCancelEnabled()},
                {"pauseCancelMs", engine.pauseCancelMs()},
                {"targetMode", engine.targetMode()},
                {"initialTimeoutMs", engine.initialTimeoutMs()},
                {"minSegmentDistance", engine.minSegmentDistance()},
                {"shapeMatchThreshold", engine.shapeMatchThreshold()},
                {"enableRockerGestures", engine.enableRockerGestures()},
                {"bypassModifier", engine.bypassModifier()},
                {"hudPosition", engine.hudPosition()},
                {"closeTabFallbackPolicy", engine.closeTabFallbackPolicy()},
                {"trailColorMode", trailColorMode},
                {"trailColor", trailColor},
                {"trailWidth", trailWidth},
                {"trailOutlineWidth", trailOutlineWidth},
                {"webSearchEngine", webSearchEngine},
                {"replaceSimilarTracks", replaceSimilarTracks},
                {"volumeFeedbackSound", volumeFeedbackSound}
            };
        });

        mb.registerHandler("gesture.updateProfile", [](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object() || !params.contains("name") || !params["name"].is_string() ||
                params["name"].get<std::string>().empty() ||
                !params.contains("mappings") || !params["mappings"].is_array()) {
                return {{"success", false}, {"error", "invalid profile"}};
            }
            auto profile = tools3000::gesture::GestureProfile::fromJson(params);
            auto& engine = tools3000::gesture::GestureEngine::instance();
            const auto previous = engine.getProfile(profile.name());

            // 校验 SendKeys 动作主键有效性：阻断新录入或修改产生的空/非法 keyStroke（杜绝 keys=0x00），
            // 同时容忍历史配置文件中同一编码已遗留的坏记录以免阻断用户修改同 Profile 下其它手势。
            for (const auto& mapping : profile.getMappings()) {
                if (mapping.action.type != tools3000::gesture::ActionType::SendKeys) {
                    continue;
                }
                if (mapping.action.keyStroke.virtualKey != 0) {
                    continue;
                }
                const auto prevMapping = previous ? previous->findMapping(mapping.gestureCode) : std::nullopt;
                const bool wasLegacyInvalid = prevMapping &&
                    prevMapping->action.type == tools3000::gesture::ActionType::SendKeys &&
                    prevMapping->action.keyStroke.virtualKey == 0;
                if (!wasLegacyInvalid) {
                    return {
                        {"success", false},
                        {"error", "invalid keyStroke"},
                        {"gestureCode", mapping.gestureCode}
                    };
                }
            }

            engine.setProfile(profile.name(), profile);
            if (!engine.saveToConfig()) {
                if (previous) engine.setProfile(previous->name(), *previous);
                else engine.removeProfile(profile.name());
                return {{"success", false}, {"error", "failed to persist profile"}};
            }
            return {{"success", true}};
        });

        mb.registerHandler("gesture.setTriggerState", [](const nlohmann::json& params) -> nlohmann::json {
            std::string profName = params.value("profile", "default");
            std::string trigger = params.value("trigger", "");
            std::string stateStr = params.value("state", "default");
            if (trigger.empty()) return {{"success", false}, {"error", "trigger is required"}};

            auto& engine = tools3000::gesture::GestureEngine::instance();
            auto profile = engine.getProfile(profName);
            if (!profile) profile = tools3000::gesture::GestureProfile(profName);

            profile->setTriggerState(trigger, tools3000::gesture::triggerStateFromString(stateStr));
            engine.setProfile(profName, *profile);
            bool ok = engine.saveToConfig();
            return {{"success", ok}};
        });

        mb.registerHandler("gesture.setTriggerBatch", [](const nlohmann::json& params) -> nlohmann::json {
            std::string profName = params.value("profile", "default");
            std::string stateStr = params.value("state", "default");

            auto& engine = tools3000::gesture::GestureEngine::instance();
            auto profile = engine.getProfile(profName);
            if (!profile) profile = tools3000::gesture::GestureProfile(profName);

            profile->setAllTriggerStates(tools3000::gesture::triggerStateFromString(stateStr));
            engine.setProfile(profName, *profile);
            bool ok = engine.saveToConfig();
            return {{"success", ok}};
        });

        mb.registerHandler("gesture.reorderMappings", [](const nlohmann::json& params) -> nlohmann::json {
            std::string profName = params.value("profile", "default");
            auto& engine = tools3000::gesture::GestureEngine::instance();
            auto profile = engine.getProfile(profName);
            if (!profile) return {{"success", false}, {"error", "profile not found"}};

            if (params.contains("fromIndex") && params.contains("toIndex")) {
                size_t fromIdx = params["fromIndex"].get<size_t>();
                size_t toIdx = params["toIndex"].get<size_t>();
                profile->moveMapping(fromIdx, toIdx);
            } else if (params.contains("orderedCodes") && params["orderedCodes"].is_array()) {
                std::vector<std::string> codes = params["orderedCodes"].get<std::vector<std::string>>();
                profile->reorderMappings(codes);
            }

            engine.setProfile(profName, *profile);
            bool ok = engine.saveToConfig();
            return {{"success", ok}};
        });

        mb.registerHandler("gesture.setPaused", [](const nlohmann::json& params) -> nlohmann::json {
            bool paused = params.value("paused", false);
            auto& engine = tools3000::gesture::GestureEngine::instance();
            const bool success = engine.isEnabled() ? engine.setPaused(paused) : true;
            return {
                {"success", success},
                {"paused", engine.isPaused()},
                {"enabled", engine.isEnabled()},
                {"active", engine.isEnabled() && !engine.isPaused()}
            };
        });

        mb.registerHandler("gesture.setRecordingMode", [](const nlohmann::json& params) -> nlohmann::json {
            bool recording = params.value("recording", false);
            tools3000::gesture::GestureEngine::instance().setRecordingMode(recording);
            return {
                {"success", true},
                {"recording", tools3000::gesture::GestureEngine::instance().isRecordingMode()}
            };
        });

        mb.registerHandler("gesture.startScreenRecord", [](const nlohmann::json& params) -> nlohmann::json {
            auto& engine = tools3000::gesture::GestureEngine::instance();
            auto opts = parseScreenRecordOptions(params);

            // 若手势主开关当前关闭导致钩子未启动，自动临时拉起引擎运行时，录制结束或取消后主线程自动回收卸载
            if (!engine.isRunning()) {
                if (!engine.start()) {
                    const auto lang = tools3000::core::UiI18n::getEffectiveLanguage();
                    const bool isZh = (lang == tools3000::core::UiLanguage::ZhCN ||
                                       lang == tools3000::core::UiLanguage::ZhTW);
                    return {
                        {"success", false},
                        {"recording", false},
                        {"error", isZh
                            ? "无法安装系统鼠标钩子，请先启用鼠标手势"
                            : "Failed to install mouse hook; please enable mouse gestures first"}
                    };
                }
                opts.ownsTemporaryRuntime = true;
            }

            const bool ok = engine.startScreenRecord(
                [](const tools3000::gesture::ScreenRecordResult& result) {
                    tools3000::core::MessageBridge::instance().pushEvent(
                        "gesture.screenRecordCaptured",
                        screenRecordResultToJson(result));
                },
                [](const std::string& reason) {
                    tools3000::core::MessageBridge::instance().pushEvent(
                        "gesture.screenRecordCancelled",
                        {{"reason", reason}});
                },
                opts);

            return {
                {"success", ok},
                {"recording", engine.isScreenRecording()},
                {"timeoutMs", opts.timeoutMs}
            };
        });

        mb.registerHandler("gesture.cancelScreenRecord", [](const nlohmann::json& params) -> nlohmann::json {
            std::string reason = "cancelled";
            if (params.is_object() && params.contains("reason") && params["reason"].is_string()) {
                const std::string requested = params["reason"].get<std::string>();
                if (requested == "escape" || requested == "cancelled" || requested == "timeout") {
                    reason = requested;
                }
            }
            auto& engine = tools3000::gesture::GestureEngine::instance();
            const bool cancelled = engine.cancelScreenRecord(reason);
            return {
                {"success", true},
                {"recording", engine.isScreenRecording()},
                {"cancelled", cancelled}
            };
        });

        mb.registerHandler("gesture.getScopeRules", [](const nlohmann::json&) -> nlohmann::json {
            return tools3000::gesture::GestureEngine::instance().scopeRules().toJson();
        });

        mb.registerHandler("gesture.updateScopeRules", [](const nlohmann::json& params) -> nlohmann::json {
            const nlohmann::json& rules = (params.is_object() && params.contains("rules")) ? params["rules"] : params;
            if (!rules.is_array()) {
                return {{"success", false}, {"error", "rules must be an array"}};
            }
            auto& engine = tools3000::gesture::GestureEngine::instance();

            // 原子事务支持 (#189)：若携带可选 initProfile，在同一写盘事务内先初始化缺失的专属 Profile，
            // 再更新 ScopeRules 并执行唯一一次 saveToConfig()，彻底消灭双 RPC 并发踩盘导致的重启失效！
            std::optional<std::string> createdProfileName;
            if (params.is_object() && params.contains("initProfile") && params["initProfile"].is_object()) {
                const auto& ip = params["initProfile"];
                const std::string profName = ip.value("name", "");
                if (!profName.empty() && ip.contains("mappings") && ip["mappings"].is_array() &&
                    !engine.getProfile(profName).has_value()) {
                    auto initProf = tools3000::gesture::GestureProfile::fromJson(ip);
                    if (!initProf.name().empty()) {
                        engine.setProfile(initProf.name(), initProf);
                        createdProfileName = initProf.name();
                    }
                }
            }

            const auto previous = engine.scopeRules().toJson();
            engine.scopeRules().loadFromJson(rules);
            if (!engine.saveToConfig()) {
                engine.scopeRules().loadFromJson(previous);
                if (createdProfileName.has_value()) {
                    engine.removeProfile(*createdProfileName);
                }
                engine.refreshForegroundBypass();
                return {{"success", false}, {"error", "failed to persist scope rules"}};
            }
            engine.refreshForegroundBypass();
            return {{"success", true}};
        });

        // 注册 HotCorner 相关 IPC
        // hotcorner.getSettings —— 返回 8 热区 × 6 模态、多显示器配置与实时显示器拓扑（100% 兼容旧版 corners）
        mb.registerHandler("hotcorner.getSettings", [](const nlohmann::json&) -> nlohmann::json {
            auto& hce = tools3000::gesture::HotCornerEngine::instance();
            LOG_DEBUG("IPC: hotcorner.getSettings 查询触发角配置");
            return hotcorner_codec::buildGetSettingsResponse(
                hce.getSharedProfile(),
                hce.getMonitorOverrides(),
                HotCornerEngine::enumerateMonitors(),
                hce.isEnabled(),
                hce.autoBypassFullscreen(),
                hce.triggerDelay(),
                hce.showZoneIndicator(),
                hce.ignoreSharedEdges());
        });

        // hotcorner.updateSettings —— 更新角落/贴边动作、交互模态、多显示器覆写、延迟与指示条开关
        mb.registerHandler("hotcorner.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
            LOG_INFO("IPC: hotcorner.updateSettings 更新触发角配置");
            return updateHotCornerSettings(params);
        });

        gestureEngine.loadFromConfig();
        
        // 加载 HotCorner 配置并启动
        auto& config = tools3000::core::ConfigManager::instance();
        tools3000::core::MouseHook::instance().setInjectedMousePolicy(
            tools3000::core::MouseHook::parseInjectedMousePolicy(
                config.get<std::string>("/gesture/injectedMousePolicy", "auto")));
        auto& hce = tools3000::gesture::HotCornerEngine::instance();
        loadHotCornerStateFromConfig(hce);

        hotkeys.setHotkeyFeatureEnabled("Pause Gestures", gestureEngine.isEnabled());
        if (gestureEngine.isEnabled()) {
            if (!gestureEngine.start()) {
                LOG_ERROR("GesturePlugin: 手势引擎启动失败");
                return false;
            }
        } else {
            LOG_INFO("GesturePlugin: mouse gestures disabled in config, skipping mouse hook installation");
        }
        tools3000::core::EventBus::instance().publish(
            tools3000::core::GesturePauseChangedEvent{!gestureEngine.isEnabled() || gestureEngine.isPaused()});
        if (hce.isEnabled()) {
            hce.start();
        }
        return true;
    }

    void shutdown() override {
        LOG_INFO("GesturePlugin: 卸载手势引擎");
        auto& bridge = tools3000::core::MessageBridge::instance();
        bridge.unregisterHandlersByPrefix("gesture.");
        bridge.unregisterHandlersByPrefix("hotcorner.");
        tools3000::core::HotkeyManager::instance().unregisterHotkey("Pause Gestures");
        tools3000::core::EventBus::instance().unsubscribeAndWait(m_pauseSubscription);
        m_pauseSubscription = 0;
        tools3000::core::EventBus::instance().unsubscribeAndWait(m_cancelSubscription);
        m_cancelSubscription = 0;
        tools3000::core::EventBus::instance().unsubscribeAndWait(m_sessionSubscription);
        m_sessionSubscription = 0;
        tools3000::core::EventBus::instance().unsubscribeAndWait(m_powerSubscription);
        m_powerSubscription = 0;
        tools3000::core::EventBus::instance().unsubscribeAndWait(m_themeSubscription);
        m_themeSubscription = 0;
        tools3000::core::EventBus::instance().unsubscribeAndWait(m_configSyncSubscription);
        m_configSyncSubscription = 0;

        auto& gestureEngine = tools3000::gesture::GestureEngine::instance();
        gestureEngine.saveToConfig();
        gestureEngine.stop();
        gestureEngine.setPauseChangedCallback(nullptr);
        tools3000::gesture::HotCornerEngine::instance().stop();
        // 严禁 clearHandlers()：仅注销本插件独有的 PauseGestures 与手势专用钩子，避免连坐清空宿主级内置命令导致键盘映射失效
        auto& commandBus = tools3000::core::BuiltinCommandBus::instance();
        commandBus.unregisterHandler(tools3000::gesture::BuiltinCommand::PauseGestures);
        commandBus.unregisterHandler(tools3000::gesture::BuiltinCommand::DisableGesturesForCurrentApp);
        commandBus.clearFeedbackToastSink();
        commandBus.clearGestureExecutionHooks();
    }

private:
    tools3000::core::SubscriptionId m_pauseSubscription = 0;
    tools3000::core::SubscriptionId m_cancelSubscription = 0;
    tools3000::core::SubscriptionId m_sessionSubscription = 0;
    tools3000::core::SubscriptionId m_powerSubscription = 0;
    tools3000::core::SubscriptionId m_themeSubscription = 0;
    tools3000::core::SubscriptionId m_configSyncSubscription = 0;
};

} // namespace tools3000::gesture

PLUGIN_API tools3000::core::IPlugin* CreatePlugin() {
    static tools3000::gesture::GesturePlugin instance;
    return &instance;
}

PLUGIN_API std::uint32_t GetPluginAbiVersion() {
    return tools3000::core::CurrentPluginAbiVersion;
}
