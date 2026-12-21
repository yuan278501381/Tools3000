#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HotCornerConfigCodec.h — 触发角与贴边 8 热区 × 6 模态 × 多显示器 JSON 编解码与兼容迁移
//
// 职责：
//   1. 将单槽 HotCornerConfig / HotZoneProfile / MonitorHotZoneOverride 序列化为前后端统一 JSON
//   2. 100% 兼容旧版 /gesture/hotCorners/{topLeft,topRight,bottomLeft,bottomRight} + *Param 键
//   3. 支持新版 /gesture/hotCorners/{shared,monitors,showZoneIndicator,ignoreSharedEdges} 读写与局部补丁
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_HOTCORNER_CONFIG_CODEC_H
#define TOOLS3000_GESTURE_HOTCORNER_CONFIG_CODEC_H

#include "gesture/HotCornerEngine.h"
#include "gesture/HotCornerTypes.h"
#include "gesture/GestureAction.h"

#include <nlohmann/json.hpp>
#include <algorithm>
#include <array>
#include <cmath>
#include <optional>
#include <string>
#include <string_view>
#include <unordered_map>
#include <vector>

namespace tools3000::gesture {

namespace hotcorner_codec {

inline std::string trimParam(std::string param) {
    while (!param.empty() && std::isspace(static_cast<unsigned char>(param.front()))) {
        param.erase(param.begin());
    }
    while (!param.empty() && std::isspace(static_cast<unsigned char>(param.back()))) {
        param.pop_back();
    }
    return param;
}

inline std::optional<int> parseCommandIndex(std::string_view raw) {
    if (raw.empty()) return std::nullopt;
    if (raw == "capture") return static_cast<int>(BuiltinCommand::TakeScreenshot);
    if (raw == "search") return static_cast<int>(BuiltinCommand::ToggleSearch);
    if (raw == "translate" || raw == "quick_translate") return static_cast<int>(BuiltinCommand::QuickTranslate);
    int value = 0;
    bool neg = false;
    size_t i = 0;
    if (raw[0] == '-') {
        neg = true;
        i = 1;
    }
    if (i >= raw.size()) return std::nullopt;
    for (; i < raw.size(); ++i) {
        if (raw[i] < '0' || raw[i] > '9') return std::nullopt;
        value = value * 10 + (raw[i] - '0');
        if (value > 10000) return std::nullopt;
    }
    if (neg) value = -value;
    if (value == -1 || isValidBuiltinCommandIndex(value)) {
        return value;
    }
    return std::nullopt;
}

inline std::optional<std::string> parseKeyStroke(std::string_view rawShortcut) {
    std::string trimmed(rawShortcut);
    trimmed = trimParam(std::move(trimmed));
    if (trimmed.empty()) {
        return std::string(HotCornerEngine::kHotkeyActionPrefix);
    }
    const KeyStroke ks = KeyStroke::fromString(trimmed);
    if (ks.virtualKey == 0) {
        return std::nullopt;
    }
    return std::string(HotCornerEngine::kHotkeyActionPrefix) + ks.toString();
}

/// 将单个槽位配置编码为前端标准动作对象
inline nlohmann::json actionToJson(const HotCornerConfig& cfg) {
    const std::string& raw = cfg.action;
    if (raw.empty()) {
        return {
            {"actionType", "none"},
            {"commandIndex", -1},
            {"keyStroke", ""},
            {"commandParam", ""},
            {"raw", ""}
        };
    }

    const std::string_view hotkeyPrefix(HotCornerEngine::kHotkeyActionPrefix);
    if (raw.size() >= hotkeyPrefix.size() && raw.compare(0, hotkeyPrefix.size(), hotkeyPrefix) == 0) {
        return {
            {"actionType", "hotkey"},
            {"commandIndex", -1},
            {"keyStroke", raw.substr(hotkeyPrefix.size())},
            {"commandParam", ""},
            {"raw", raw}
        };
    }

    const std::string_view runPrefix(HotCornerEngine::kRunProgramActionPrefix);
    if (raw.size() >= runPrefix.size() && raw.compare(0, runPrefix.size(), runPrefix) == 0) {
        const std::string prog = raw.substr(runPrefix.size());
        return {
            {"actionType", "run"},
            {"commandIndex", -1},
            {"keyStroke", ""},
            {"programPath", prog},
            {"programArgs", cfg.commandParam},
            {"commandParam", cfg.commandParam},
            {"value", prog},
            {"action", raw},
            {"raw", raw}
        };
    }

    const std::string_view shellPrefix(HotCornerEngine::kShellCommandActionPrefix);
    if (raw.size() >= shellPrefix.size() && raw.compare(0, shellPrefix.size(), shellPrefix) == 0) {
        const std::string cmd = raw.substr(shellPrefix.size());
        return {
            {"actionType", "shell"},
            {"commandIndex", -1},
            {"keyStroke", ""},
            {"shellCommand", cmd},
            {"commandParam", cfg.commandParam},
            {"value", cmd},
            {"action", raw},
            {"raw", raw}
        };
    }

    const std::string_view luaPrefix(HotCornerEngine::kLuaScriptActionPrefix);
    if (raw.size() >= luaPrefix.size() && raw.compare(0, luaPrefix.size(), luaPrefix) == 0) {
        const std::string script = raw.substr(luaPrefix.size());
        return {
            {"actionType", "lua"},
            {"commandIndex", -1},
            {"keyStroke", ""},
            {"luaScript", script},
            {"commandParam", cfg.commandParam},
            {"value", script},
            {"action", raw},
            {"raw", raw}
        };
    }

    std::string cmd = raw;
    const std::string_view builtinPrefix(HotCornerEngine::kBuiltinActionPrefix);
    if (cmd.size() >= builtinPrefix.size() && cmd.compare(0, builtinPrefix.size(), builtinPrefix) == 0) {
        cmd = cmd.substr(builtinPrefix.size());
    }
    std::string param = cfg.commandParam;
    if (const size_t colonPos = cmd.find(':'); colonPos != std::string::npos) {
        if (param.empty()) {
            param = cmd.substr(colonPos + 1);
        }
        cmd = cmd.substr(0, colonPos);
    }
    if (const auto idx = parseCommandIndex(cmd); idx && *idx >= 0) {
        return {
            {"actionType", "builtin"},
            {"commandIndex", *idx},
            {"keyStroke", ""},
            {"commandParam", param},
            {"raw", raw}
        };
    }
    return {
        {"actionType", "none"},
        {"commandIndex", -1},
        {"keyStroke", ""},
        {"commandParam", ""},
        {"raw", ""}
    };
}

/// 解析前端传入或配置文件中的单个槽位动作（支持字符串、整数、对象三种形态）
inline std::optional<HotCornerConfig> parseActionJson(const nlohmann::json& value) {
    const std::string_view hotkeyPrefix(HotCornerEngine::kHotkeyActionPrefix);
    const std::string_view builtinPrefix(HotCornerEngine::kBuiltinActionPrefix);
    const std::string_view runPrefix(HotCornerEngine::kRunProgramActionPrefix);
    const std::string_view shellPrefix(HotCornerEngine::kShellCommandActionPrefix);
    const std::string_view luaPrefix(HotCornerEngine::kLuaScriptActionPrefix);

    if (value.is_string()) {
        const std::string text = value.get<std::string>();
        if (text.empty()) {
            return HotCornerConfig{"", ""};
        }
        if (text == "capture" || text == "search" || text == "translate" || text == "quick_translate") {
            return HotCornerConfig{text, ""};
        }
        if (text.size() >= hotkeyPrefix.size() && text.compare(0, hotkeyPrefix.size(), hotkeyPrefix) == 0) {
            const auto ks = parseKeyStroke(std::string_view(text).substr(hotkeyPrefix.size()));
            if (!ks) return std::nullopt;
            return HotCornerConfig{*ks, ""};
        }
        if (text.size() >= runPrefix.size() && text.compare(0, runPrefix.size(), runPrefix) == 0) {
            const std::string prog = trimParam(text.substr(runPrefix.size()));
            if (prog.empty()) return std::nullopt;
            return HotCornerConfig{std::string(runPrefix) + prog, ""};
        }
        if (text.size() >= shellPrefix.size() && text.compare(0, shellPrefix.size(), shellPrefix) == 0) {
            const std::string cmd = trimParam(text.substr(shellPrefix.size()));
            if (cmd.empty()) return std::nullopt;
            return HotCornerConfig{std::string(shellPrefix) + cmd, ""};
        }
        if (text.size() >= luaPrefix.size() && text.compare(0, luaPrefix.size(), luaPrefix) == 0) {
            const std::string script = trimParam(text.substr(luaPrefix.size()));
            if (script.empty()) return std::nullopt;
            return HotCornerConfig{std::string(luaPrefix) + script, ""};
        }
        std::string builtinText = text;
        if (builtinText.size() >= builtinPrefix.size() &&
            builtinText.compare(0, builtinPrefix.size(), builtinPrefix) == 0) {
            builtinText = builtinText.substr(builtinPrefix.size());
        }
        if (builtinText == "capture" || builtinText == "search" ||
            builtinText == "translate" || builtinText == "quick_translate") {
            return HotCornerConfig{builtinText, ""};
        }
        if (const size_t colonPos = builtinText.find(':'); colonPos != std::string::npos) {
            const std::string_view idxView(builtinText.data(), colonPos);
            const auto idx = parseCommandIndex(idxView);
            if (!idx || *idx < 0) return std::nullopt;
            return HotCornerConfig{std::to_string(*idx), trimParam(builtinText.substr(colonPos + 1))};
        }
        if (const auto idx = parseCommandIndex(builtinText)) {
            if (*idx < 0) return HotCornerConfig{"", ""};
            return HotCornerConfig{std::to_string(*idx), ""};
        }
        return std::nullopt;
    }

    if (value.is_object()) {
        const std::string actionType = value.value("actionType", "");
        if (actionType == "none") {
            return HotCornerConfig{"", ""};
        }
        if (actionType == "hotkey") {
            if (!value.contains("keyStroke") || !value["keyStroke"].is_string()) {
                return HotCornerConfig{std::string(hotkeyPrefix), ""};
            }
            const auto ks = parseKeyStroke(value["keyStroke"].get<std::string>());
            if (!ks) return std::nullopt;
            return HotCornerConfig{*ks, ""};
        }
        if (actionType == "run") {
            std::string prog;
            if (value.contains("programPath") && value["programPath"].is_string()) {
                prog = trimParam(value["programPath"].get<std::string>());
            } else if (value.contains("value") && value["value"].is_string()) {
                prog = trimParam(value["value"].get<std::string>());
            } else if (value.contains("action") && value["action"].is_string()) {
                prog = trimParam(value["action"].get<std::string>());
            }
            if (prog.size() >= runPrefix.size() && prog.compare(0, runPrefix.size(), runPrefix) == 0) {
                prog = trimParam(prog.substr(runPrefix.size()));
            }
            if (prog.empty()) return std::nullopt;
            std::string args;
            if (value.contains("programArgs") && value["programArgs"].is_string()) {
                args = trimParam(value["programArgs"].get<std::string>());
            } else if (value.contains("commandParam") && value["commandParam"].is_string()) {
                args = trimParam(value["commandParam"].get<std::string>());
            }
            return HotCornerConfig{std::string(runPrefix) + prog, std::move(args)};
        }
        if (actionType == "shell") {
            std::string cmd;
            if (value.contains("shellCommand") && value["shellCommand"].is_string()) {
                cmd = trimParam(value["shellCommand"].get<std::string>());
            } else if (value.contains("value") && value["value"].is_string()) {
                cmd = trimParam(value["value"].get<std::string>());
            } else if (value.contains("action") && value["action"].is_string()) {
                cmd = trimParam(value["action"].get<std::string>());
            }
            if (cmd.size() >= shellPrefix.size() && cmd.compare(0, shellPrefix.size(), shellPrefix) == 0) {
                cmd = trimParam(cmd.substr(shellPrefix.size()));
            }
            if (cmd.empty()) return std::nullopt;
            std::string param;
            if (value.contains("commandParam") && value["commandParam"].is_string()) {
                param = trimParam(value["commandParam"].get<std::string>());
            }
            return HotCornerConfig{std::string(shellPrefix) + cmd, std::move(param)};
        }
        if (actionType == "lua") {
            std::string script;
            if (value.contains("luaScript") && value["luaScript"].is_string()) {
                script = trimParam(value["luaScript"].get<std::string>());
            } else if (value.contains("value") && value["value"].is_string()) {
                script = trimParam(value["value"].get<std::string>());
            } else if (value.contains("action") && value["action"].is_string()) {
                script = trimParam(value["action"].get<std::string>());
            }
            if (script.size() >= luaPrefix.size() && script.compare(0, luaPrefix.size(), luaPrefix) == 0) {
                script = trimParam(script.substr(luaPrefix.size()));
            }
            if (script.empty()) return std::nullopt;
            std::string param;
            if (value.contains("commandParam") && value["commandParam"].is_string()) {
                param = trimParam(value["commandParam"].get<std::string>());
            }
            return HotCornerConfig{std::string(luaPrefix) + script, std::move(param)};
        }
        if (actionType == "builtin" || value.contains("commandIndex")) {
            if (!value.contains("commandIndex") || !value["commandIndex"].is_number_integer()) {
                return std::nullopt;
            }
            const int index = value["commandIndex"].get<int>();
            if (index == -1) return HotCornerConfig{"", ""};
            if (!isValidBuiltinCommandIndex(index)) return std::nullopt;
            std::string param;
            if (value.contains("commandParam") && value["commandParam"].is_string()) {
                param = trimParam(value["commandParam"].get<std::string>());
            } else if (value.contains("builtinParam") && value["builtinParam"].is_string()) {
                param = trimParam(value["builtinParam"].get<std::string>());
            }
            return HotCornerConfig{std::to_string(index), std::move(param)};
        }
        if (value.contains("action") && value["action"].is_string()) {
            auto parsed = parseActionJson(value["action"]);
            if (!parsed) return std::nullopt;
            if (value.contains("commandParam") && value["commandParam"].is_string()) {
                parsed->commandParam = trimParam(value["commandParam"].get<std::string>());
            }
            return parsed;
        }
        return std::nullopt;
    }

    if (value.is_number_integer()) {
        const int index = value.get<int>();
        if (index == -1) return HotCornerConfig{"", ""};
        if (!isValidBuiltinCommandIndex(index)) return std::nullopt;
        return HotCornerConfig{std::to_string(index), ""};
    }

    return std::nullopt;
}

/// 紧凑磁盘持久化形态（仅写非空槽位，保持 config.json 极简清爽）
inline nlohmann::json profileToStorageJson(const HotZoneProfile& profile) {
    nlohmann::json out = nlohmann::json::object();
    for (HotZone z : kAllHotZones) {
        const auto& slots = profile.zone(z);
        if (!slots.hasAnyAction()) {
            continue;
        }
        nlohmann::json zoneObj = nlohmann::json::object();
        for (HotZoneTrigger t : kAllHotZoneTriggers) {
            const auto& cfg = slots.get(t);
            if (!cfg.empty()) {
                nlohmann::json entry = {{"action", cfg.action}};
                if (!cfg.commandParam.empty()) {
                    entry["commandParam"] = cfg.commandParam;
                }
                zoneObj[hotZoneTriggerToKey(t)] = std::move(entry);
            }
        }
        if (!zoneObj.empty()) {
            out[hotZoneToKey(z)] = std::move(zoneObj);
        }
    }
    return out;
}

/// 完整 UI 消费形态（包含全部 8 热区与 6 模态，方便前端零分支渲染）
inline nlohmann::json profileToUiJson(const HotZoneProfile& profile) {
    nlohmann::json out = nlohmann::json::object();
    for (HotZone z : kAllHotZones) {
        nlohmann::json zoneObj = nlohmann::json::object();
        for (HotZoneTrigger t : kAllHotZoneTriggers) {
            zoneObj[hotZoneTriggerToKey(t)] = actionToJson(profile.get(z, t));
        }
        out[hotZoneToKey(z)] = std::move(zoneObj);
    }
    return out;
}

/// 从 JSON 对象加载 8 热区 × 6 模态方案（容错跳过未知键）
inline HotZoneProfile profileFromJson(const nlohmann::json& j) {
    HotZoneProfile profile{};
    if (!j.is_object()) {
        return profile;
    }
    for (const auto& [zoneKey, zoneVal] : j.items()) {
        const auto zoneOpt = hotZoneFromKey(zoneKey);
        if (!zoneOpt || !zoneVal.is_object()) {
            continue;
        }
        for (const auto& [trigKey, trigVal] : zoneVal.items()) {
            const auto trigOpt = hotZoneTriggerFromKey(trigKey);
            if (!trigOpt) {
                continue;
            }
            if (const auto parsed = parseActionJson(trigVal)) {
                profile.set(*zoneOpt, *trigOpt, *parsed);
            }
        }
    }
    return profile;
}

/// 从 /gesture/hotCorners 配置块加载完整状态（100% 向后兼容仅含 topLeft..bottomRight 的旧配置）
inline void loadHotCornerSectionFromJson(
    const nlohmann::json& section,
    HotZoneProfile& outShared,
    std::unordered_map<std::string, MonitorHotZoneOverride>& outMonitors,
    bool& outEnabled,
    bool& outAutoBypassFullscreen,
    int& outTriggerDelay,
    bool& outShowZoneIndicator,
    bool& outIgnoreSharedEdges) {
    outShared = HotZoneProfile{};
    outMonitors.clear();
    outEnabled = false;
    outAutoBypassFullscreen = true;
    outTriggerDelay = 300;
    outShowZoneIndicator = true;
    outIgnoreSharedEdges = true;

    // Issue #399 / #416 防“默认右上角截图幽灵复活”：
    // 只要存在显式 schemaInitialized == true（即便云同步/外部清洗工具剥离了空对象 shared:{} / monitors:{} 与空字符串）
    // 或存在新版 shared / monitors 对象，就绝对禁止回填历史默认的 topRight="capture" / bottomRight="search"。
    const bool isObj = section.is_object();
    const bool schemaInitialized =
        isObj && section.contains("schemaInitialized") &&
        section["schemaInitialized"].is_boolean() &&
        section["schemaInitialized"].get<bool>();
    const bool hasShared = isObj && section.contains("shared") && section["shared"].is_object();
    const bool hasMonitors = isObj && section.contains("monitors") && section["monitors"].is_object();
    const bool allowLegacyDefaultFallback = !schemaInitialized && !hasShared && !hasMonitors;
    if (hasShared) {
        outShared = profileFromJson(section["shared"]);
    }

    // 同步旧版 4 角顶层字段（若不存在 shared 则以旧版字段作为迁移事实源；若同时存在则以 shared 为准，避免覆盖）
    const std::array<std::pair<const char*, HotZone>, 4> legacyCorners{{
        {"topLeft", HotZone::TopLeft},
        {"topRight", HotZone::TopRight},
        {"bottomLeft", HotZone::BottomLeft},
        {"bottomRight", HotZone::BottomRight}
    }};
    for (const auto& [key, zone] : legacyCorners) {
        const bool hasKey = isObj && section.contains(key);
        const std::string paramKey = std::string(key) + "Param";
        if (!hasShared) {
            std::string defaultAct;
            if (zone == HotZone::TopRight) defaultAct = "capture";
            else if (zone == HotZone::BottomRight) defaultAct = "search";

            if (hasKey) {
                if (auto parsed = parseActionJson(section[key])) {
                    if (isObj && section.contains(paramKey) && section[paramKey].is_string()) {
                        const std::string p = trimParam(section[paramKey].get<std::string>());
                        if (!p.empty()) {
                            parsed->commandParam = p;
                        }
                    }
                    outShared.set(zone, HotZoneTrigger::Hover, *parsed);
                }
            } else if (allowLegacyDefaultFallback && !defaultAct.empty()) {
                outShared.set(zone, HotZoneTrigger::Hover, HotCornerConfig{defaultAct, ""});
            }
        }
    }

    if (!isObj) {
        return;
    }

    if (section.contains("enabled") && section["enabled"].is_boolean()) {
        outEnabled = section["enabled"].get<bool>();
    }
    if (section.contains("autoBypassFullscreen") && section["autoBypassFullscreen"].is_boolean()) {
        outAutoBypassFullscreen = section["autoBypassFullscreen"].get<bool>();
    }
    if (section.contains("triggerDelay") && section["triggerDelay"].is_number_integer()) {
        outTriggerDelay = std::clamp(section["triggerDelay"].get<int>(), 100, 2000);
    } else if (section.contains("delay") && section["delay"].is_number_integer()) {
        outTriggerDelay = std::clamp(section["delay"].get<int>(), 100, 2000);
    }
    if (section.contains("showZoneIndicator") && section["showZoneIndicator"].is_boolean()) {
        outShowZoneIndicator = section["showZoneIndicator"].get<bool>();
    }
    if (section.contains("ignoreSharedEdges") && section["ignoreSharedEdges"].is_boolean()) {
        outIgnoreSharedEdges = section["ignoreSharedEdges"].get<bool>();
    }

    if (section.contains("monitors") && section["monitors"].is_object()) {
        for (const auto& [rawMonId, monVal] : section["monitors"].items()) {
            if (!monVal.is_object()) continue;
            const std::string monId = normalizeMonitorDeviceKey(rawMonId);
            MonitorHotZoneOverride ov;
            ov.mode = monitorScopeModeFromString(monVal.value("mode", "inherit"));
            if (monVal.contains("zones") && monVal["zones"].is_object()) {
                ov.profile = profileFromJson(monVal["zones"]);
            }
            if (ov.mode != MonitorScopeMode::Inherit || ov.profile.hasAnyAction()) {
                outMonitors[monId] = std::move(ov);
            }
        }
    }
}

/// 构造完整磁盘持久化 JSON（同步维护旧版 topLeft..bottomRight 镜像，支持零损回滚）
inline nlohmann::json buildStorageSectionJson(
    const HotZoneProfile& shared,
    const std::unordered_map<std::string, MonitorHotZoneOverride>& monitors,
    bool enabled,
    bool autoBypassFullscreen,
    int triggerDelay,
    bool showZoneIndicator,
    bool ignoreSharedEdges) {
    nlohmann::json monitorsJson = nlohmann::json::object();
    for (const auto& [monId, ov] : monitors) {
        if (ov.mode == MonitorScopeMode::Inherit && !ov.profile.hasAnyAction()) {
            continue;
        }
        nlohmann::json entry = {
            {"mode", monitorScopeModeToString(ov.mode)}
        };
        if (ov.profile.hasAnyAction()) {
            entry["zones"] = profileToStorageJson(ov.profile);
        }
        monitorsJson[monId] = std::move(entry);
    }

    const auto& tl = shared.get(HotZone::TopLeft, HotZoneTrigger::Hover);
    const auto& tr = shared.get(HotZone::TopRight, HotZoneTrigger::Hover);
    const auto& bl = shared.get(HotZone::BottomLeft, HotZoneTrigger::Hover);
    const auto& br = shared.get(HotZone::BottomRight, HotZoneTrigger::Hover);

    return {
        {"schemaInitialized", true},
        {"enabled", enabled},
        {"autoBypassFullscreen", autoBypassFullscreen},
        {"triggerDelay", std::clamp(triggerDelay, 100, 2000)},
        {"showZoneIndicator", showZoneIndicator},
        {"ignoreSharedEdges", ignoreSharedEdges},
        {"topLeft", tl.action},
        {"topRight", tr.action},
        {"bottomLeft", bl.action},
        {"bottomRight", br.action},
        {"topLeftParam", tl.commandParam},
        {"topRightParam", tr.commandParam},
        {"bottomLeftParam", bl.commandParam},
        {"bottomRightParam", br.commandParam},
        {"shared", profileToStorageJson(shared)},
        {"monitors", std::move(monitorsJson)}
    };
}

/// 将实时探测到的显示器拓扑列表序列化为 UI JSON 数组
inline nlohmann::json detectedMonitorsToJson(const std::vector<MonitorRectInfo>& monitors) {
    nlohmann::json arr = nlohmann::json::array();
    for (const auto& m : monitors) {
        arr.push_back({
            {"id", m.id},
            {"deviceName", m.deviceName},
            {"displayName", m.displayName},
            {"index", m.index},
            {"isPrimary", m.isPrimary},
            {"left", m.rcMonitor.left},
            {"top", m.rcMonitor.top},
            {"width", m.width()},
            {"height", m.height()},
            {"dpiScale", std::round(m.dpiScale * 100.0) / 100.0}
        });
    }
    return arr;
}

/// 构造 hotcorner.getSettings 完整响应（100% 兼容旧版 corners.* 与新版 shared/monitors/detectedMonitors）
inline nlohmann::json buildGetSettingsResponse(
    const HotZoneProfile& shared,
    const std::unordered_map<std::string, MonitorHotZoneOverride>& monitors,
    const std::vector<MonitorRectInfo>& detectedMonitors,
    bool enabled,
    bool autoBypassFullscreen,
    int triggerDelay,
    bool showZoneIndicator,
    bool ignoreSharedEdges) {
    nlohmann::json monitorsUi = nlohmann::json::object();
    for (const auto& [monId, ov] : monitors) {
        monitorsUi[monId] = {
            {"mode", monitorScopeModeToString(ov.mode)},
            {"zones", profileToUiJson(ov.profile)}
        };
    }

    return {
        {"enabled", enabled},
        {"autoBypassFullscreen", autoBypassFullscreen},
        {"delay", std::clamp(triggerDelay, 100, 2000)},
        {"showZoneIndicator", showZoneIndicator},
        {"ignoreSharedEdges", ignoreSharedEdges},
        {"corners", {
            {"topLeft", actionToJson(shared.get(HotZone::TopLeft, HotZoneTrigger::Hover))},
            {"topRight", actionToJson(shared.get(HotZone::TopRight, HotZoneTrigger::Hover))},
            {"bottomLeft", actionToJson(shared.get(HotZone::BottomLeft, HotZoneTrigger::Hover))},
            {"bottomRight", actionToJson(shared.get(HotZone::BottomRight, HotZoneTrigger::Hover))}
        }},
        {"shared", profileToUiJson(shared)},
        {"monitors", std::move(monitorsUi)},
        {"detectedMonitors", detectedMonitorsToJson(detectedMonitors)}
    };
}

}  // namespace hotcorner_codec

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_HOTCORNER_CONFIG_CODEC_H
