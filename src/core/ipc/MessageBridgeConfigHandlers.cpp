// ─────────────────────────────────────────────────────────────────────────────
// MessageBridgeConfigHandlers.cpp — 配置、通用设置、热键、统计、性能与更新 IPC 处理器
// ─────────────────────────────────────────────────────────────────────────────

#include "core/ipc/MessageBridgeInternal.h"
#include "core/ipc/WindowKitController.h"
#include "core/i18n/UiI18n.h"
#include "core/i18n/RegionPreferences.h"
#include "core/logger/Logger.h"
#include "core/config/ConfigManager.h"
#include "core/config/TrayClickPolicy.h"
#include "core/hotkey/HotkeyConflictAdvisor.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/AutoThemeScheduler.h"
#include "core/utils/SeasonalDecorations.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/WinUtils.h"
#include "core/utils/FileManagerLauncher.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/QuickLookSelectionProvider.h"
#include "core/utils/ShellIntegrationManager.h"
#include "core/stats/StatsManager.h"
#include "core/stats/PerformanceMonitor.h"
#include "core/update/UpdateChecker.h"
#include "core/update/StarPromptPolicy.h"
#include "core/events/EventBus.h"
#include "core/backup/ConfigBackupService.h"
#include "core/translate/LlmCompletionClient.h"

#include <windows.h>
#include <shellapi.h>
#include <algorithm>
#include <array>
#include <cwchar>
#include <filesystem>
#include <optional>
#include <ranges>
#include <stdexcept>
#include <string>
#include <string_view>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace tools3000::core::bridge_detail {

std::optional<std::filesystem::path> choosePath(bool save, bool folder) {
    const bool isZh = tools3000::core::isUiLanguageChinese();
    tools3000::core::FileDialogRequest req{};
    req.ownerHwnd = nullptr;
    if (folder) {
        req.mode = tools3000::core::FileDialogMode::PickFolder;
        req.title = tools3000::core::trWCstrFor(isZh, L"选择保存目录", L"Select Save Directory");
    } else {
        req.mode = save ? tools3000::core::FileDialogMode::SaveFile : tools3000::core::FileDialogMode::OpenFile;
        if (save) {
            req.filters = {
                {tools3000::core::trWCstrFor(isZh, L"Tools3000 配置 (*.json)", L"Tools3000 Configuration (*.json)"), L"*.json"},
                {tools3000::core::trWCstrFor(isZh, L"所有文件 (*.*)", L"All Files (*.*)"), L"*.*"},
            };
            req.defaultExtension = L"json";
            req.defaultFileName = L"Tools3000-config.json";
            req.title = tools3000::core::trWCstrFor(isZh, L"导出 Tools3000 配置", L"Export Tools3000 Configuration");
        } else {
            req.filters = {
                {tools3000::core::trWCstrFor(
                    isZh,
                    L"Tools3000 备份与配置 (*.t3kpack;*.enc.t3kpack;*.t3kbak;*.enc.t3kbak;*.json)",
                    L"Tools3000 Backup & Config (*.t3kpack;*.enc.t3kpack;*.t3kbak;*.enc.t3kbak;*.json)"),
                 L"*.t3kpack;*.enc.t3kpack;*.t3kbak;*.enc.t3kbak;*.json"},
                {tools3000::core::trWCstrFor(isZh, L"Tools3000 配置 (*.json)", L"Tools3000 Configuration (*.json)"), L"*.json"},
                {tools3000::core::trWCstrFor(isZh, L"所有文件 (*.*)", L"All Files (*.*)"), L"*.*"},
            };
            req.defaultExtension = L"t3kpack";
            req.title = tools3000::core::trWCstrFor(
                isZh,
                L"导入 Tools3000 配置或备份包",
                L"Import Tools3000 Config or Backup Package");
        }
    }
    const auto res = tools3000::core::OutOfProcessFileDialog::show(req);
    if (!res.accepted || res.selectedPath.empty()) {
        return std::nullopt;
    }
    return res.selectedPath;
}

bool isPathWithin(const std::filesystem::path& candidate,
                  const std::filesystem::path& directory) {
    auto candidateIt = candidate.begin();
    for (auto directoryIt = directory.begin(); directoryIt != directory.end();
         ++directoryIt, ++candidateIt) {
        if (candidateIt == candidate.end() ||
            _wcsicmp(directoryIt->c_str(), candidateIt->c_str()) != 0) {
            return false;
        }
    }
    return true;
}

void broadcastAppearanceChangedEvent(bool notifyWindowKit) {
    auto& config = tools3000::core::ConfigManager::instance();
    if (notifyWindowKit) {
        tools3000::core::WindowKitController::instance().notifyHostEnvironmentChanged();
    }
    const std::string lang = config.get<std::string>("/general/language", "auto");
    tools3000::core::EventBus::instance().publish(tools3000::core::ConfigChangedEvent{
        "/general/language", "", lang
    });
    tools3000::core::MessageBridge::instance().pushEvent("appearance:changed", {
        {"theme", config.get<std::string>("/general/theme", "system")},
        {"dark", tools3000::core::NativeThemePalette::isEffectiveDarkMode()},
        {"accentColor", config.get<std::string>("/general/accentColor", "blue")},
        {"surfaceMaterial", config.get<std::string>("/general/surfaceMaterial", "mica")},
        {"trayIconTheme", config.get<std::string>("/general/trayIconTheme", "system")},
        {"language", lang},
        {"systemLanguage", tools3000::core::UiI18n::getSystemLanguageTag()},
        {"rawSystemLanguage", tools3000::core::UiI18n::getRawSystemLocaleTag()},
        {"resolvedLanguage", tools3000::core::UiI18n::getEffectiveLanguageTag()},
        {"activeCustomPackId", tools3000::core::UiI18n::getActiveCustomPackId()},
        {"isRtl", tools3000::core::UiI18n::isEffectiveLanguageRtl()},
        {"fontFamily", config.get<std::string>("/general/fontFamily", "auto")},
        {"uiScale", tools3000::core::dpi::normalizeUiScaleSetting(config.get<std::string>("/general/uiScale", "auto"))},
        {"seasonalDecorations", tools3000::core::readSeasonalDecorationsSetting()},
        {"seasonalMotionMode", tools3000::core::readSeasonalMotionModeSetting()},
        {"seasonalPreviewTheme", tools3000::core::readSeasonalPreviewThemeSetting()}
    });
}

namespace {

// A path selected by the native picker carries an explicit user gesture and is
// allowed outside AppData. A path supplied directly by WebView IPC does not;
// constrain that untrusted route to the application's config directory.
bool isApprovedDirectConfigPath(const std::filesystem::path& input, bool importing) {
    const std::wstring extLower = tools3000::core::WinUtils::toLower(input.extension().wstring());
    const bool extAllowed = importing
        ? (extLower == L".json" || extLower == L".t3kpack" || extLower == L".t3kbak")
        : (extLower == L".json");
    if (input.empty() || !input.is_absolute() || !extAllowed ||
        std::any_of(input.begin(), input.end(), [](const auto& component) {
            return component == L"..";
        })) {
        return false;
    }

    std::error_code ec;
    const auto approvedDirectory = std::filesystem::canonical(
        tools3000::core::WinUtils::getConfigDirectory(), ec);
    if (ec) return false;

    std::filesystem::path resolved;
    if (importing) {
        resolved = std::filesystem::canonical(input, ec);
    } else {
        const auto parent = std::filesystem::canonical(input.parent_path(), ec);
        if (!ec) resolved = (parent / input.filename()).lexically_normal();
    }
    return !ec && isPathWithin(resolved, approvedDirectory);
}

void applyLogLevel(const std::string& level) {
    using spdlog::level::level_enum;
    static const std::unordered_map<std::string, level_enum> levels = {
        {"trace", level_enum::trace}, {"debug", level_enum::debug},
        {"info", level_enum::info}, {"warn", level_enum::warn},
        {"error", level_enum::err},
    };
    if (const auto it = levels.find(level); it != levels.end()) {
        tools3000::core::Logger::setLevel(it->second);
        tools3000::core::WindowKitController::instance().notifyHostEnvironmentChanged();
    }
}

std::string canonicalHotkeyName(std::string name) {
    static const std::unordered_map<std::string, std::string> aliases = {
        {"Recording", "Record"}, {"capture", "Screenshot"},
        {"recording", "Record"}, {"ocr", "OCR"},
        {"gesturePause", "Pause Gestures"},
    };
    if (const auto it = aliases.find(name); it != aliases.end()) return it->second;
    return name;
}

std::unordered_set<std::string> readFullscreenExemptHotkeysFromConfig() {
    std::unordered_set<std::string> result;
    const auto raw = tools3000::core::ConfigManager::instance().get<json>(
        "/hotkeys/fullscreenExempt", json::array());
    if (!raw.is_array()) {
        return result;
    }
    for (const auto& item : raw) {
        if (!item.is_string()) {
            continue;
        }
        std::string name = canonicalHotkeyName(item.get<std::string>());
        if (!name.empty()) {
            result.insert(std::move(name));
        }
    }
    return result;
}

std::unordered_set<std::string> readForceHookHotkeysFromConfig() {
    std::unordered_set<std::string> result;
    const auto raw = tools3000::core::ConfigManager::instance().get<json>(
        std::string(tools3000::core::kForceHookHotkeysConfigKey), json::array());
    if (!raw.is_array()) {
        return result;
    }
    for (const auto& item : raw) {
        if (!item.is_string()) {
            continue;
        }
        std::string name = canonicalHotkeyName(item.get<std::string>());
        if (!name.empty()) {
            result.insert(std::move(name));
        }
    }
    return result;
}

std::vector<std::string> sortedStringList(const std::unordered_set<std::string>& items) {
    std::vector<std::string> sorted(items.begin(), items.end());
    std::sort(sorted.begin(), sorted.end());
    return sorted;
}

}  // namespace

void syncRuntimeSettingsFromConfig(const char* source) {
    auto& config = tools3000::core::ConfigManager::instance();
    const bool desiredAutoStart = config.get<bool>("/general/autoStart", false);
    setAutoStart(desiredAutoStart);

    const std::string language = config.get<std::string>("/general/language", "auto");
    tools3000::core::UiI18n::setConfiguredLanguage(language);
    tools3000::core::UiI18n::reloadCustomPacks();
    tools3000::core::Logger::setLanguage(language);
    applyLogLevel(config.get<std::string>("/general/logLevel", tools3000::core::Logger::kDefaultLogLevel));
    tools3000::core::Logger::setRetentionDays(config.get<uint32_t>("/general/logRetentionDays", 7));

    tools3000::core::WinUtils::setFullscreenPolicyMode(
        tools3000::core::WinUtils::parseFullscreenPolicyMode(
            config.get<std::string>("/general/fullscreenMode", "smart")));

    tools3000::core::KeyboardHook::instance().syncConfigCache();

    // 同步按键统计采集总开关与长按连发策略至运行期原子状态
    {
        const bool statsEnabled = config.get<bool>(
            tools3000::core::StatsManager::kConfigKeyEnabled,
            tools3000::core::StatsManager::kDefaultCollectionEnabled);
        const bool statsCountKeyRepeat = config.get<bool>(
            tools3000::core::StatsManager::kConfigKeyCountKeyRepeat,
            tools3000::core::StatsManager::kDefaultCountKeyRepeat);
        auto& statsMgr = tools3000::core::StatsManager::instance();
        statsMgr.setCollectionEnabled(statsEnabled);
        statsMgr.setCountKeyRepeat(statsCountKeyRepeat);
        if (!statsEnabled) {
            tools3000::core::KeyboardHook::instance().resetStatsRepeatFilter();
        }
    }

    auto& hotkeyMgr = tools3000::core::HotkeyManager::instance();
    hotkeyMgr.setUserFullscreenExemptHotkeys(readFullscreenExemptHotkeysFromConfig());
    hotkeyMgr.setForceHookHotkeys(readForceHookHotkeysFromConfig());
    for (const auto& entry : hotkeyMgr.getAllHotkeys()) {
        const std::string cfgKey = "/hotkeys/" + entry.name;
        if (!config.has(cfgKey)) {
            continue;
        }
        const std::string text = config.get<std::string>(cfgKey, "");
        if (text.empty()) {
            hotkeyMgr.clearHotkey(entry.name);
        } else if (const auto parsed = tools3000::core::HotkeyDef::fromString(text)) {
            hotkeyMgr.rebindHotkey(entry.name, *parsed);
        }
    }
    // 同步独立开关 /search/takeoverWinS 对应的辅助接管热键 "Takeover Win+S Search"
    {
        const tools3000::core::HotkeyDef kWinSDef{tools3000::core::ModKey::Win, 'S'};
        const bool takeoverWinS = config.get<bool>("/search/takeoverWinS", false);
        const auto toggleSearchDef = hotkeyMgr.getHotkeyDef("Toggle Search");
        if (takeoverWinS && !(toggleSearchDef.has_value() && *toggleSearchDef == kWinSDef)) {
            (void)hotkeyMgr.rebindHotkey("Takeover Win+S Search", kWinSDef);
        } else {
            (void)hotkeyMgr.clearHotkey("Takeover Win+S Search");
        }
    }

    const std::string theme = config.get<std::string>("/general/theme", "system");
    const std::string accentColor = config.get<std::string>("/general/accentColor", "blue");
    const std::string surfaceMaterial = config.get<std::string>("/general/surfaceMaterial", "mica");
    const std::string trayIconTheme = config.get<std::string>("/general/trayIconTheme", "system");
    const std::string fontFamily = config.get<std::string>("/general/fontFamily", "auto");
    const std::string uiScale = tools3000::core::dpi::normalizeUiScaleSetting(
        config.get<std::string>("/general/uiScale", "auto"));
    tools3000::core::WinUtils::setUiScalePreference(uiScale);

    tools3000::core::WinUtils::applyNativeMenuTheme(theme);
    tools3000::core::WindowKitController::instance().notifyHostEnvironmentChanged();
    tools3000::core::EventBus::instance().publish(tools3000::core::ThemeChangedEvent{
        theme,
        accentColor,
        trayIconTheme
    });
    tools3000::core::EventBus::instance().publish(tools3000::core::ConfigChangedEvent{
        "/general/language", "", language
    });
    // 广播根路径批量同步事件（DIP 解耦），驱动各独立插件（如 GesturePlugin）即时热重载并重跑向前迁移
    tools3000::core::EventBus::instance().publish(tools3000::core::ConfigChangedEvent{
        "/", "", (source && source[0] != '\0') ? std::string(source) : std::string("config_sync")
    });
    tools3000::core::MessageBridge::instance().pushEvent("appearance:changed", {
        {"theme", theme},
        {"dark", tools3000::core::NativeThemePalette::isEffectiveDarkMode()},
        {"accentColor", accentColor},
        {"surfaceMaterial", surfaceMaterial},
        {"trayIconTheme", trayIconTheme},
        {"language", language},
        {"systemLanguage", tools3000::core::UiI18n::getSystemLanguageTag()},
        {"rawSystemLanguage", tools3000::core::UiI18n::getRawSystemLocaleTag()},
        {"resolvedLanguage", tools3000::core::UiI18n::getEffectiveLanguageTag()},
        {"activeCustomPackId", tools3000::core::UiI18n::getActiveCustomPackId()},
        {"isRtl", tools3000::core::UiI18n::isEffectiveLanguageRtl()},
        {"fontFamily", fontFamily},
        {"uiScale", uiScale}
    });
    tools3000::core::MessageBridge::instance().pushEvent("config:changed", {
        {"source", source}
    });
    tools3000::core::UpdateChecker::instance().onSettingsChanged(
        config.get<bool>("/general/checkUpdates", true),
        config.get<bool>("/general/autoDownloadUpdates", true));
    syncFullscreenRuntimeState();
    // 通过依赖倒置 (DIP) 回调通知宿主热重载动作流热键、超级面板热键与文本扩展器短语库
    tools3000::core::backup::ConfigBackupService::instance().notifyPostConfigSync(source);
}

void registerConfigHandlers(MessageBridge& bridge) {
    bridge.registerHandler("config.get", [](const json& params) -> json {
        std::string key = params.value("key", "");
        if (key.empty() || key.front() != '/') {
            throw std::invalid_argument("key must be a JSON pointer beginning with '/'");
        }
        auto& config = ConfigManager::instance();
        if (config.has(key)) return config.get<json>(key);
        return nullptr;
    });
    bridge.registerHandler("config.set", [](const json& params) -> json {
        std::string key = params.value("key", "");
        if (key.empty() || key.front() != '/') {
            throw std::invalid_argument("key must be a JSON pointer beginning with '/'");
        }
        json value = params.value("value", json{});
        const bool saved = ConfigManager::instance().set(key, value);
        return {{"success", saved}, {"error", saved ? "" : "failed to persist config"}};
    });

    bridge.registerHandler("stats.getToday", [](const json&) -> json {
        return StatsManager::instance().getTodayStats().toJson();
    });
    bridge.registerHandler("stats.getHistory", [](const json& params) -> json {
        int days = std::clamp(params.value("days", 7), 1, 366);
        return StatsManager::instance().getHistory(days);
    });
    bridge.registerHandler("stats.getTotal", [](const json&) -> json {
        return StatsManager::instance().getTotalStats();
    });
    bridge.registerHandler("stats.clearToday", [](const json&) -> json {
        StatsManager::instance().clearToday();
        return {{"success", true}};
    });
    bridge.registerHandler("stats.clearAll", [](const json&) -> json {
        StatsManager::instance().clearAll();
        LOG_INFO("All keyboard and mouse statistics cleared");
        return {{"success", true}};
    });
    bridge.registerHandler("stats.getSettings", [](const json&) -> json {
        const auto& cfg = ConfigManager::instance();
        return {
            {"enabled", cfg.get<bool>(
                StatsManager::kConfigKeyEnabled, StatsManager::kDefaultCollectionEnabled)},
            {"countKeyRepeat", cfg.get<bool>(
                StatsManager::kConfigKeyCountKeyRepeat, StatsManager::kDefaultCountKeyRepeat)}
        };
    });
    bridge.registerHandler("stats.updateSettings", [](const json& params) -> json {
        if (!params.is_object()) {
            return {{"success", false}, {"error", "invalid stats settings"}};
        }
        auto& cfg = ConfigManager::instance();
        auto& stats = StatsManager::instance();
        bool enabled = cfg.get<bool>(
            StatsManager::kConfigKeyEnabled, StatsManager::kDefaultCollectionEnabled);
        bool countKeyRepeat = cfg.get<bool>(
            StatsManager::kConfigKeyCountKeyRepeat, StatsManager::kDefaultCountKeyRepeat);

        bool hasEnabled = false;
        bool hasCountKeyRepeat = false;
        if (params.contains("enabled")) {
            if (!params["enabled"].is_boolean()) {
                return {{"success", false}, {"error", "enabled must be boolean"}};
            }
            enabled = params["enabled"].get<bool>();
            hasEnabled = true;
        }
        if (params.contains("countKeyRepeat")) {
            if (!params["countKeyRepeat"].is_boolean()) {
                return {{"success", false}, {"error", "countKeyRepeat must be boolean"}};
            }
            countKeyRepeat = params["countKeyRepeat"].get<bool>();
            hasCountKeyRepeat = true;
        }

        if (hasEnabled) {
            if (!cfg.set<bool>(StatsManager::kConfigKeyEnabled, enabled)) {
                return {{"success", false}, {"error", "failed to persist stats enabled"}};
            }
            stats.setCollectionEnabled(enabled);
            if (!enabled) {
                KeyboardHook::instance().resetStatsRepeatFilter();
            }
        }
        if (hasCountKeyRepeat) {
            if (!cfg.set<bool>(StatsManager::kConfigKeyCountKeyRepeat, countKeyRepeat)) {
                return {{"success", false}, {"error", "failed to persist stats countKeyRepeat"}};
            }
            stats.setCountKeyRepeat(countKeyRepeat);
        }

        if (hasEnabled || hasCountKeyRepeat) {
            (void)cfg.flush();
            MessageBridge::instance().pushEvent("settings:domainsInvalidated", {
                {"domains", json::array({"stats"})}
            });
            LOG_INFO("Stats settings updated: enabled={}, countKeyRepeat={}", enabled, countKeyRepeat);
        }
        return {
            {"success", true},
            {"enabled", enabled},
            {"countKeyRepeat", countKeyRepeat}
        };
    });
    bridge.registerHandler("stats.getKeyboardLockStates", [](const json&) -> json {
#if defined(_WIN32)
        const bool numLock = (::GetKeyState(VK_NUMLOCK) & 0x0001) != 0;
        const bool capsLock = (::GetKeyState(VK_CAPITAL) & 0x0001) != 0;
        const bool scrollLock = (::GetKeyState(VK_SCROLL) & 0x0001) != 0;
        return {
            {"numLock", numLock},
            {"capsLock", capsLock},
            {"scrollLock", scrollLock}
        };
#else
        return {
            {"numLock", false},
            {"capsLock", false},
            {"scrollLock", false}
        };
#endif
    });

    // ── 性能监控与跨硬件资源治理画像（只读 SSOT）─────────────────────────
    bridge.registerHandler("perf.getResourceProfile", [](const json&) -> json {
        const auto& hw = currentFullHostHardwareSnapshot();
        bool appDataOnHdd = hw.systemDriveRotational;
        try {
            appDataOnHdd = WinUtils::isPathOnRotationalDisk(WinUtils::getAppDataDirectory());
        } catch (...) {
        }
        const auto snap = buildResourceProfileSnapshot(hw, appDataOnHdd);
        const auto& b = snap.budgets;
        using C = ResourceGovernanceConstants;
        constexpr uint64_t kMiB = 1024ULL * 1024ULL;
        const double maxMp = static_cast<double>(b.pinAutoWarmupMaxPixels / 100'000ULL) / 10.0;
        const bool isWin11 = hw.osBuildNumber >= resource_profile_detail::kWin11FirstBuild;
        auto& cfg = ConfigManager::instance();
        const std::string activeGpuiPolicy = cfg.get<std::string>(
            "/general/gpuiMemoryPolicy", defaultGpuiMemoryPolicyId(snap.budgets.memoryTier));
        constexpr int kOcrIdleMinAuto = -1;
        constexpr int kOcrIdleMinResident = 0;
        constexpr int kOcrIdleMinMax = 1440;
        const int rawOcrIdleMinutes = cfg.get<int>("/ocr/workerIdleMinutes", kOcrIdleMinAuto);
        const int normalizedOcrIdleMinutes = (rawOcrIdleMinutes < 0)
            ? kOcrIdleMinAuto
            : ((rawOcrIdleMinutes > kOcrIdleMinMax) ? kOcrIdleMinMax : rawOcrIdleMinutes);
        const int effectiveOcrIdleExitSec =
            (normalizedOcrIdleMinutes == kOcrIdleMinResident)
                ? 0
                : ((normalizedOcrIdleMinutes > 0)
                       ? (normalizedOcrIdleMinutes * 60)
                       : resolvePolicyAdjustedOcrWorkerIdleSeconds(b.ocrWorkerIdleSeconds, activeGpuiPolicy));
        std::string rawOcrBackend = cfg.get<std::string>("/ocr/computeBackend", "auto");
        for (char& ch : rawOcrBackend) {
            if (ch >= 'A' && ch <= 'Z') ch = static_cast<char>(ch - 'A' + 'a');
        }
        const std::string effectiveOcrComputeBackend =
            (rawOcrBackend == "gpu" || rawOcrBackend == "cpu") ? rawOcrBackend : std::string("auto");

        return {
            {"hardware", {
                {"memoryTier", memoryTierToString(b.memoryTier)},
                {"totalMemoryGB", snap.totalMemoryGB},
                {"storageType", hw.systemDriveRotational ? "hdd" : "ssd"},
                {"appDataOnHdd", snap.appDataOnHdd},
                {"osGeneration", isWin11 ? "win11" : "win10"},
                {"osBuildNumber", hw.osBuildNumber},
                {"isRemoteSession", hw.isRemoteSession},
                {"gpuClass", gpuAdapterClassToString(hw.gpuClass)},
                {"dedicatedVramMB", snap.dedicatedVramMB},
                {"reducedGpuEffects", b.reducedGpuEffects}
            }},
            {"budgets", {
                {"pinHotPixelBudgetMB", b.pinHotPixelBudgetBytes / kMiB},
                {"pinWarmCompressIdleSec", b.pinWarmCompressIdleMs / 1000ULL},
                {"pinAutoWarmupMaxMP", maxMp},
                {"pinAutoWarmupMaxActivePins", b.pinAutoWarmupMaxActivePins},
                {"captureHistoryMaxMemoryMB", b.captureHistoryMaxMemoryBytes / kMiB},
                {"inpaintCacheMaxMB", b.inpaintCacheMaxBytes / kMiB},
                {"inpaintUseDirectMlGpu", b.inpaintPlan.useDirectMlGpu},
                {"inpaintMaxInferSide", b.inpaintPlan.maxInferSide},
                {"inpaintIdleUnloadSec", b.inpaintPlan.idleUnloadTimeoutMs / 1000ULL},
                {"ocrWorkerSoftTrimSec", C::kOcrWorkerSoftTrimSec},
                {"ocrWorkerIdleExitSec", effectiveOcrIdleExitSec},
                {"ocrWorkerIdleMinutes", normalizedOcrIdleMinutes},
                {"ocrComputeBackend", effectiveOcrComputeBackend},
                {"deepOcrIdleUnloadSec", C::kDeepOcrIdleUnloadSec},
                {"settingsIdleDestroyMin", snap.settingsIdleDestroyMin},
                {"settingsIdleDestroySsdMin", C::kSettingsIdleDestroySsdMin},
                {"settingsIdleDestroyHddMin", C::kSettingsIdleDestroyHddMin},
                {"clipboardSuspendSec", C::kClipboardSuspendSec},
                {"clipboardIdleDestroyMin", b.clipboardIdleDestroyMs / 60'000u},
                {"clipboardThumbMaxEdgePx", C::kClipboardThumbMaxEdgePx},
                {"quickLookSuspendSec", C::kQuickLookSuspendSec},
                {"quickLookIdleDestroySec", C::kQuickLookIdleDestroySec},
                {"searchSuspendSec", C::kSearchSuspendSec},
                {"searchIdleDestroyMin", b.searchIdleDestroyMs / 60'000u},
                {"searchHistoryMaxRecords", C::kSearchHistoryMaxRecords},
                {"traySuspendSec", C::kTraySuspendSec},
                {"trayIdleDestroyMin", b.trayIdleDestroyMs / 60'000u},
                {"overlayCompositorIdleReleaseSec", b.overlayCompositorIdleReleaseMs / 1000u},
                {"idleTrimCooldownSec", b.idleTrimCooldownMs / 1000ULL},
                {"idlePrivateWsWatermarkMB", b.idlePrivateWsWatermarkBytes / kMiB},
                {"idleTotalWsWatermarkMB", b.idleTotalWsWatermarkBytes / kMiB},
                {"statsSaveIntervalSec", b.statsSaveIntervalMs / 1000u},
                {"hddPagefileGuardActive", snap.hddPagefileGuardActive},
                {"gpuiMemoryPolicy", activeGpuiPolicy},
                {"gpuiIdleExitSsdSec", snap.gpuiIdleExitSsdSec},
                {"gpuiIdleExitHddSec", C::kGpuiIdleExitHddSec},
                {"gpuiPopupIdleDestroySsdSec", C::kGpuiPopupIdleDestroySsdSec},
                {"gpuiPopupIdleDestroyHddSec", C::kGpuiPopupIdleDestroyHddSec},
                {"gpuiSearchIdleDestroySsdSec", C::kGpuiSearchIdleDestroySsdSec},
                {"gpuiSearchIdleDestroyHddSec", C::kGpuiSearchIdleDestroyHddSec},
                {"gpuiQuickLookIdleDestroySsdSec", C::kGpuiQuickLookIdleDestroySsdSec},
                {"gpuiQuickLookIdleDestroyHddSec", C::kGpuiQuickLookIdleDestroyHddSec}
            }}
        };
    });

    bridge.registerHandler("perf.getMetrics", [](const json&) -> json {
        return PerformanceMonitor::instance().getMetrics().toJson();
    });
    bridge.registerHandler("perf.trimMemory", [](const json&) -> json {
        const auto before = PerformanceMonitor::instance().sampleNow();
        // 用户在设置页显式点击「立即清理内存」：绕过节流且允许在 HDD 上执行完整工作集收缩，
        // 同时通过 EventBus 零耦合通知 GPUI 宿主执行隐藏窗销毁与物理工作集修剪
        WinUtils::trimWorkingSet(true, true);
        EventBus::instance().publish(ConfigChangedEvent{"/perf/trimMemoryRequested", "1"});
        const auto after = PerformanceMonitor::instance().sampleNow();
        WinUtils::scheduleQuietIdleTrim(1500);
        return {
            {"success", true},
            {"beforePrivateMemoryMB", before.privateMemoryMB},
            {"afterPrivateMemoryMB", after.privateMemoryMB},
            {"beforeMemoryMB", before.memoryMB},
            {"afterMemoryMB", after.memoryMB},
            {"metrics", after.toJson()}
        };
    });

    // ── 配置管理（导入/导出/重置）────────────────────────────────────────
    bridge.registerHandler("config.export", [](const json& params) -> json {
        std::optional<std::filesystem::path> selected;
        const auto supplied = params.value("path", "");
        if (!supplied.empty()) {
            const std::filesystem::path candidate = WinUtils::utf8ToWstring(supplied);
            if (!isApprovedDirectConfigPath(candidate, false)) {
                LOG_WARN("拒绝 WebView IPC 提供的未授权配置导出路径");
                return {{"success", false}, {"error", "path is outside the approved config directory"}};
            }
            selected = candidate;
        } else {
            selected = choosePath(true);
        }
        if (!selected) return {{"success", false}, {"cancelled", true}};
        auto path = *selected;
        bool ok = ConfigManager::instance().exportTo(path);
        return {{"success", ok}, {"path", WinUtils::wstringToUtf8(path.wstring())}};
    });
    bridge.registerHandler("config.import", [](const json& params) -> json {
        std::string path = params.is_object() ? params.value("path", "") : "";
        const std::string passphrase = params.is_object() ? params.value("passphrase", "") : "";
        if (path.empty()) {
            const auto selected = choosePath(false);
            if (!selected) return {{"success", false}, {"cancelled", true}};
            path = WinUtils::wstringToUtf8(selected->wstring());
        } else {
            const std::filesystem::path candidate = WinUtils::utf8ToWstring(path);
            if (!isApprovedDirectConfigPath(candidate, true)) {
                LOG_WARN("拒绝 WebView IPC 提供的未授权配置导入路径");
                return {{"success", false}, {"error", "path is outside the approved config directory"}};
            }
        }
        const std::filesystem::path importPath = WinUtils::utf8ToWstring(path);
        const std::wstring extLower = WinUtils::toLower(importPath.extension().wstring());
        const bool isPackExt = (extLower == L".t3kpack" || extLower == L".t3kbak");

        bool delegateToBackupService = isPackExt;
        tools3000::core::backup::BackupPackageSummary inspectedSummary{};
        bool inspectedOk = false;
        if (!delegateToBackupService && extLower == L".json") {
            std::string inspectErr;
            inspectedOk = tools3000::core::backup::ConfigBackupService::inspectLocalPackageFile(
                importPath, passphrase, inspectedSummary, inspectErr);
            if (inspectedOk &&
                (inspectedSummary.encrypted ||
                 inspectedSummary.format == tools3000::core::backup::kBackupFormatV2 ||
                 inspectedSummary.format == tools3000::core::backup::kBackupFormatV1 ||
                 inspectedSummary.format == tools3000::core::backup::kBackupEnvelopeFormat)) {
                delegateToBackupService = true;
            }
        }

        if (delegateToBackupService) {
            using namespace tools3000::core::backup;
            auto& svc = ConfigBackupService::instance();
            std::string effectivePassphrase = passphrase;
            if (!inspectedOk) {
                std::string inspectErr;
                inspectedOk = ConfigBackupService::inspectLocalPackageFile(
                    importPath, effectivePassphrase, inspectedSummary, inspectErr);
            }
            if (inspectedOk && inspectedSummary.requiresPassphrase && effectivePassphrase.empty()) {
                const std::string savedPass = svc.resolveRuntimeConfig(nullptr).encryptionPassphrase;
                if (!savedPass.empty()) {
                    BackupPackageSummary retrySummary{};
                    std::string retryErr;
                    if (ConfigBackupService::inspectLocalPackageFile(
                            importPath, savedPass, retrySummary, retryErr) &&
                        !retrySummary.requiresPassphrase) {
                        effectivePassphrase = savedPass;
                        inspectedSummary = std::move(retrySummary);
                    }
                }
            }
            if (inspectedOk && inspectedSummary.requiresPassphrase && effectivePassphrase.empty()) {
                return {
                    {"success", false},
                    {"errorCode", "passphrase_required"},
                    {"error", "passphrase_required"},
                    {"requiresPassphrase", true},
                    {"encrypted", true},
                    {"filePath", path},
                    {"summary", ConfigBackupService::summaryToJson(inspectedSummary)},
                };
            }

            BackupScope restoreScope = inspectedOk ? inspectedSummary.scope : svc.getSettings().scope;
            if (params.is_object() && params.contains("scope") && params["scope"].is_object()) {
                restoreScope = ConfigBackupService::scopeFromJson(params["scope"], restoreScope);
            } else if (restoreScope.includeClipboard && !svc.getClipboardBackupProvider().importSnapshot) {
                restoreScope.includeClipboard = false;
            }
            const auto res = svc.importLocalPackageNow(importPath, restoreScope, effectivePassphrase);
            const bool restoredSettings = res.success &&
                restoreScope.includeSettings &&
                ((res.hasSummary && res.summary.hasSettings) ||
                 res.restoredTextExpanderRules > 0 ||
                 res.restoredTranslateHistory > 0 ||
                 res.restoredTranslateVocab > 0);
            if (restoredSettings) {
                syncRuntimeSettingsFromConfig("import");
            } else if (res.success && res.restoredGestureScripts > 0) {
                MessageBridge::instance().pushEvent("config:changed", {{"source", "import"}});
            }
            json out = ConfigBackupService::resultToJson(res);
            out["filePath"] = path;
            out["path"] = path;
            return out;
        }

        bool ok = ConfigManager::instance().importFrom(importPath);
        if (ok) {
            syncRuntimeSettingsFromConfig("import");
        }
        return {{"success", ok}};
    });
    bridge.registerHandler("config.reset", [](const json&) -> json {
        // 只有备份成功后才允许清空，避免磁盘异常时造成不可逆的数据丢失。
        auto& cfg = ConfigManager::instance();
        if (!cfg.exportTo(
                WinUtils::getConfigDirectory() / "config_backup.json")) {
            return {{"success", false}, {"error", "failed to back up config"}};
        }
        // 保留本机零隐私去重与 72h 首次安装时间戳，杜绝用户恢复默认设置造成同日/同月重复统计
        const int64_t preservedFirstSeen = cfg.get<int64_t>("/app/firstSeenUnix", 0);
        const std::string preservedPingDay = cfg.get<std::string>("/update/lastPingDay", "");
        const std::string preservedPingWeek = cfg.get<std::string>("/update/lastPingWeek", "");
        const std::string preservedPingMonth = cfg.get<std::string>("/update/lastPingMonth", "");
        const std::string preservedEnvMonth = cfg.get<std::string>("/update/lastEnvPingMonth", "");
        const std::string preservedModMonth = cfg.get<std::string>("/update/lastModPingMonth", "");
        const std::string preservedRolloutSeed = cfg.get<std::string>("/update/rolloutSeed", "");
        const std::string preservedStarState = cfg.get<std::string>(kStarPromptStateConfigKey, "");
        const int preservedStarSnoozeCount = cfg.get<int>(kStarPromptSnoozeCountConfigKey, 0);
        const int64_t preservedStarLastSnooze = cfg.get<int64_t>(kStarPromptLastSnoozedUnixConfigKey, 0);

        const bool reset = cfg.reset();
        if (reset) {
            if (preservedFirstSeen > 0) cfg.set<int64_t>("/app/firstSeenUnix", preservedFirstSeen);
            if (!preservedPingDay.empty()) cfg.set<std::string>("/update/lastPingDay", preservedPingDay);
            if (!preservedPingWeek.empty()) cfg.set<std::string>("/update/lastPingWeek", preservedPingWeek);
            if (!preservedPingMonth.empty()) cfg.set<std::string>("/update/lastPingMonth", preservedPingMonth);
            if (!preservedEnvMonth.empty()) cfg.set<std::string>("/update/lastEnvPingMonth", preservedEnvMonth);
            if (!preservedModMonth.empty()) cfg.set<std::string>("/update/lastModPingMonth", preservedModMonth);
            if (!preservedRolloutSeed.empty()) cfg.set<std::string>("/update/rolloutSeed", preservedRolloutSeed);
            if (!preservedStarState.empty()) cfg.set<std::string>(kStarPromptStateConfigKey, preservedStarState);
            if (preservedStarSnoozeCount > 0) cfg.set<int>(kStarPromptSnoozeCountConfigKey, preservedStarSnoozeCount);
            if (preservedStarLastSnooze > 0) cfg.set<int64_t>(kStarPromptLastSnoozedUnixConfigKey, preservedStarLastSnooze);
            cfg.set("/general/autoStart", false);
            (void)cfg.flush();
            WinUtils::setFullscreenPolicyMode(FullscreenPolicyMode::Smart);
            syncRuntimeSettingsFromConfig("reset");
            syncFullscreenRuntimeState();
            LOG_INFO("配置已重置为默认值");
        }
        return {{"success", reset}, {"error", reset ? "" : "failed to persist config"}};
    });

    // ── 快捷键管理 ───────────────────────────────────────────────────────
    auto buildHotkeysOverviewJson = []() -> json {
        auto& hkMgr = HotkeyManager::instance();
        const auto allEntries = hkMgr.getAllHotkeys();

        // 仅当存在实际外部冲突时懒采集一次进程快照与内部占用表，常温 0 冲突时 0 额外开销
        bool advisorPrepared = false;
        std::vector<std::string> runningProcs;
        std::vector<HotkeyDef> internalUsed;
        auto prepareExternalAdvisor = [&]() {
            if (advisorPrepared) {
                return;
            }
            advisorPrepared = true;
            runningProcs = HotkeyConflictAdvisor::snapshotRunningProcessNamesLower();
            internalUsed.reserve(allEntries.size());
            for (const auto& item : allEntries) {
                if (!item.def.isEmpty()) {
                    internalUsed.push_back(item.def);
                }
            }
        };

        json hotkeys = json::array();
        for (const auto& entry : allEntries) {
            // 独立开关控制的 Win+S 接管热键仅在已绑定非空时展示，避免默认关闭态污染快捷键一览表
            if (entry.name == "Takeover Win+S Search" && entry.def.isEmpty()) {
                continue;
            }
            json row = {
                {"name", entry.name},
                {"shortcut", entry.def.toString()},
                {"registered", entry.registered},
                {"armed", entry.armed},
                {"scope", entry.scope},
                {"suspendedByApp", entry.suspendedByApp},
                {"excludedApps", entry.excludedApps},
                {"fullscreenExempt", entry.fullscreenExempt},
                {"userFullscreenExempt", entry.userFullscreenExempt},
                {"forceHook", entry.forceHook},
                {"conflict", entry.conflict},
                {"conflictType", entry.conflictType},
                {"conflictWith", entry.conflictWith}
            };
            if (entry.conflict && entry.conflictType == "external" && !entry.def.isEmpty()) {
                prepareExternalAdvisor();
                const auto advice = HotkeyConflictAdvisor::diagnoseExternalConflict(
                    entry.def,
                    internalUsed,
                    runningProcs,
                    [&hkMgr](const HotkeyDef& cand) { return hkMgr.probeExternalHotkeyOccupied(cand); });
                row["suspectedOccupant"] = advice.suspectedOccupant;
                row["suggestedAlternatives"] = advice.suggestedAlternatives;
            }
            hotkeys.push_back(std::move(row));
        }
        auto hotkeyPriorityRank = [](std::string_view name) noexcept -> int {
            static constexpr std::array<std::string_view, 30> kPriorityOrder = {
                "Screenshot",
                "Repeat Last Capture",
                "Quick Fullscreen Capture",
                "Quick Window Capture",
                "Toggle Clipboard",
                "Toggle Search",
                "Search In Current Folder",
                "Takeover Win+S Search",
                "Paste Queue Next",
                "Toggle Paste Queue Recording",
                "Paste Queue Auto-Fill Tab",
                "Pin Paste",
                "Pin Toggle",
                "Pin Hide All",
                "Pin Arrange",
                "OCR",
                "Translate Selection",
                "Record",
                "Record Pause",
                "Record Snapshot",
                "Mute System Audio",
                "Mute Microphone",
                "Dialog Quick Jump",
                "Dialog Inline Search",
                "WindowKit: Open Workspace Hub",
                "Toggle Spotlight",
                "Toggle Screen Annotator",
                "Toggle Keycast",
                "Quick Add Todo",
                "Pause Gestures",
            };
            for (size_t i = 0; i < kPriorityOrder.size(); ++i) {
                if (kPriorityOrder[i] == name) {
                    return static_cast<int>(i);
                }
            }
            return 10000;
        };
        std::sort(hotkeys.begin(), hotkeys.end(), [&](const json& a, const json& b) {
            const std::string na = a.value("name", "");
            const std::string nb = b.value("name", "");
            const int ra = hotkeyPriorityRank(na);
            const int rb = hotkeyPriorityRank(nb);
            if (ra != rb) return ra < rb;
            return na < nb;
        });
        return hotkeys;
    };
    bridge.registerHandler("hotkey.getAll", [buildHotkeysOverviewJson](const json&) -> json {
        return buildHotkeysOverviewJson();
    });
    bridge.registerHandler("hotkey.reconcile", [buildHotkeysOverviewJson](const json& params) -> json {
        const auto summary = HotkeyManager::instance().reconcileHotkeys(
            "manual_recheck", /*scheduleRetryOnFailure=*/false);
        if (summary.recovered > 0) {
            MessageBridge::instance().pushEvent("hotkeys:changed", {
                {"source", "manual_recheck"},
                {"recovered", summary.recovered},
            });
        }
        json hotkeys = buildHotkeysOverviewJson();
        if (params.is_object() && params.value("includeSummary", false)) {
            return {
                {"hotkeys", std::move(hotkeys)},
                {"attempted", summary.attempted},
                {"recovered", summary.recovered},
                {"failed", summary.failed},
                {"retryScheduled", summary.retryScheduled},
            };
        }
        return hotkeys;
    });
    bridge.registerHandler("hotkey.rebind", [](const json& params) -> json {
        const std::string name = canonicalHotkeyName(params.value("name", ""));
        const std::string text = params.value("hotkey", "");
        const bool allowDangerousCommon = params.value("allowDangerousCommon", false);
        if (name.empty()) {
            return {{"success", false}, {"error", "invalid hotkey"}};
        }
        auto& manager = HotkeyManager::instance();
        const auto entries = manager.getAllHotkeys();
        const auto previous = std::ranges::find_if(entries, [&name](const auto& entry) {
            return entry.name == name;
        });
        if (previous == entries.end()) {
            return {{"success", false}, {"error", "unknown hotkey"}};
        }
        auto syncDomainHotkeyMirror = [](const std::string& hotkeyName, const std::string& shortcutStr) {
            if (hotkeyName == "Dialog Quick Jump") {
                ConfigManager::instance().set("/dialog/quickJumpHotkey", shortcutStr);
                DialogHotkeysChangedEvent ev{};
                ev.quickJumpHotkey = shortcutStr;
                ev.hasQuickJump = true;
                EventBus::instance().publish(ev);
                MessageBridge::instance().pushEvent("dialog:configChanged", {{"quickJumpHotkey", shortcutStr}});
            } else if (hotkeyName == "Dialog Inline Search") {
                ConfigManager::instance().set("/dialog/inlineSearchHotkey", shortcutStr);
                DialogHotkeysChangedEvent ev{};
                ev.inlineSearchHotkey = shortcutStr;
                ev.hasInlineSearch = true;
                EventBus::instance().publish(ev);
                MessageBridge::instance().pushEvent("dialog:configChanged", {{"inlineSearchHotkey", shortcutStr}});
            } else if (hotkeyName == "Toggle Spotlight") {
                ConfigManager::instance().set("/spotlight/triggerHotkey", shortcutStr);
                ConfigManager::instance().set("/spotlight/triggerDoubleCtrl", !shortcutStr.empty());
                SpotlightHotkeyChangedEvent ev{};
                ev.triggerHotkey = shortcutStr;
                EventBus::instance().publish(ev);
                MessageBridge::instance().pushEvent("spotlight:stateChanged", {
                    {"triggerHotkey", shortcutStr},
                    {"triggerDoubleCtrl", !shortcutStr.empty()},
                });
            } else if (hotkeyName == "Toggle Screen Annotator") {
                const bool annotEnabled = ConfigManager::instance().get<bool>("/screenAnnotator/enabled", true);
                HotkeyManager::instance().setHotkeyArmed(hotkeyName, annotEnabled && !shortcutStr.empty());
                MessageBridge::instance().pushEvent("screenAnnotator:stateChanged", {
                    {"triggerHotkey", shortcutStr},
                });
            } else if (hotkeyName == "Toggle Search") {
                const HotkeyDef winSDef{ModKey::Win, 'S'};
                const auto parsedDef = shortcutStr.empty() ? std::optional<HotkeyDef>{} : HotkeyDef::fromString(shortcutStr);
                const bool isWinS = parsedDef.has_value() && (*parsedDef == winSDef);
                const bool takeoverWinS = ConfigManager::instance().get<bool>("/search/takeoverWinS", false);
                if (takeoverWinS && !isWinS) {
                    const auto curTakeover = HotkeyManager::instance().getHotkeyDef("Takeover Win+S Search");
                    if (!curTakeover.has_value() || curTakeover->isEmpty()) {
                        (void)HotkeyManager::instance().rebindHotkey("Takeover Win+S Search", winSDef);
                    }
                }
                MessageBridge::instance().pushEvent("search:settingsChanged", {{"hotkey", shortcutStr}});
            } else if (hotkeyName == "Takeover Win+S Search" && shortcutStr.empty()) {
                ConfigManager::instance().set("/search/takeoverWinS", false);
                MessageBridge::instance().pushEvent("search:settingsChanged", {{"takeoverWinS", false}});
            } else if (hotkeyName == "Toggle Clipboard") {
                ClipboardHotkeysChangedEvent ev{};
                ev.hotkey = shortcutStr;
                ev.hasHotkey = true;
                EventBus::instance().publish(ev);
                MessageBridge::instance().pushEvent("clipboard:settingsChanged", {{"hotkey", shortcutStr}});
            } else if (hotkeyName == "Paste Queue Next") {
                ClipboardHotkeysChangedEvent ev{};
                ev.pasteQueuePasteHotkey = shortcutStr;
                ev.hasPasteQueuePasteHotkey = true;
                EventBus::instance().publish(ev);
                MessageBridge::instance().pushEvent("clipboard:settingsChanged", {{"pasteQueuePasteHotkey", shortcutStr}});
            } else if (hotkeyName == "Toggle Paste Queue Recording") {
                ClipboardHotkeysChangedEvent ev{};
                ev.pasteQueueRecordHotkey = shortcutStr;
                ev.hasPasteQueueRecordHotkey = true;
                EventBus::instance().publish(ev);
                MessageBridge::instance().pushEvent("clipboard:settingsChanged", {{"pasteQueueRecordHotkey", shortcutStr}});
            } else if (hotkeyName == "Paste Queue Auto-Fill Tab") {
                ClipboardHotkeysChangedEvent ev{};
                ev.pasteQueueAutoFillHotkey = shortcutStr;
                ev.hasPasteQueueAutoFillHotkey = true;
                EventBus::instance().publish(ev);
                MessageBridge::instance().pushEvent("clipboard:settingsChanged", {{"pasteQueueAutoFillHotkey", shortcutStr}});
            } else if (hotkeyName.rfind("WindowKit: ", 0) == 0) {
                WindowKitController::instance().syncHotkeyFromOverview(hotkeyName, shortcutStr);
            }
            MessageBridge::instance().pushEvent("hotkeys:changed", {{"name", hotkeyName}, {"shortcut", shortcutStr}});
        };
        if (text.empty()) {
            if (!manager.clearHotkey(name)) {
                return {{"success", false}, {"error", "could not disable hotkey"}};
            }
            if (!ConfigManager::instance().set("/hotkeys/" + name, "")) {
                if (!previous->def.isEmpty()) {
                    const bool prevDangerous =
                        (previous->def.safetyLevel() == HotkeySafetyLevel::DangerousCommon);
                    manager.rebindHotkey(name, previous->def, prevDangerous);
                }
                return {{"success", false}, {"error", "failed to persist hotkey"},
                        {"name", name}, {"shortcut", previous->def.toString()}};
            }
            HotkeyManager::syncConfirmedDangerousHotkeyConfig(name, HotkeyDef{}, false);
            syncDomainHotkeyMirror(name, "");
            return {{"success", true}, {"name", name}, {"shortcut", ""}};
        }
        const auto parsed = HotkeyDef::fromString(text);
        if (!parsed) {
            LOG_WARN("hotkey.rebind rejected invalid or reserved shortcut: name={}, raw={}", name, text);
            return {{"success", false}, {"error", "invalid hotkey"}};
        }

        const HotkeySafetyLevel safety = HotkeyManager::classifySafety(*parsed);
        if (safety == HotkeySafetyLevel::HardBlocked) {
            return {
                {"success", false},
                {"error", "system_reserved_hotkey"},
                {"safetyLevel", "hard_blocked"},
                {"hotkey", text},
                {"name", name},
                {"shortcut", previous->def.toString()}
            };
        }
        // 裸单字母/数字/空格/标点/编辑键（无任何修饰键且非安全功能键）：绝对禁止全局绑定，
        // 即使传入 allowDangerousCommon=true 亦严词拒绝，杜绝误弹二次确认或锁死键盘输入。
        if (!parsed->isSafe(/*allowDangerousCommon=*/true)) {
            const std::string unsafeReason = UiI18n::trUtf8(
                "字母、数字与符号键不可单独绑定，请搭配 Ctrl、Alt、Win 或 Shift 使用",
                "Letter, digit, and symbol keys cannot be bound alone; combine with Ctrl, Alt, Win, or Shift");
            return {
                {"success", false},
                {"error", unsafeReason},
                {"conflictType", "unsafe"},
                {"conflictWith", unsafeReason},
                {"safetyLevel", "hard_blocked"},
                {"hotkey", text},
                {"name", name},
                {"shortcut", previous->def.toString()}
            };
        }
        if (safety == HotkeySafetyLevel::DangerousCommon && !allowDangerousCommon) {
            return {
                {"success", false},
                {"error", "dangerous_common_hotkey"},
                {"safetyLevel", "dangerous_common"},
                {"dangerousCommon", true},
                {"hotkey", text},
                {"name", name},
                {"shortcut", previous->def.toString()}
            };
        }

        // 若用户将 Toggle Search 重绑为 Win+S 且当前独立接管热键 Takeover Win+S Search 正占用 Win+S，
        // 自动先释放 Takeover Win+S Search 避免自我撞车；重绑或落盘失败时完整回滚。
        const HotkeyDef kWinSDef{ModKey::Win, 'S'};
        bool releasedTakeoverWinSForToggleSearch = false;
        if (name == "Toggle Search" && (*parsed == kWinSDef)) {
            const auto curTakeover = manager.getHotkeyDef("Takeover Win+S Search");
            if (curTakeover.has_value() && (*curTakeover == kWinSDef)) {
                releasedTakeoverWinSForToggleSearch = manager.clearHotkey("Takeover Win+S Search");
            }
        }
        auto restoreTakeoverWinSIfNeeded = [&]() {
            if (releasedTakeoverWinSForToggleSearch) {
                (void)manager.rebindHotkey("Takeover Win+S Search", kWinSDef);
                releasedTakeoverWinSForToggleSearch = false;
            }
        };

        // 所有热键统一前置执行内部与外部冲突校验并返回结构化 conflictType / conflictWith
        const auto preConflict = manager.checkConflict(*parsed, name, allowDangerousCommon);
        if (preConflict.hasConflict) {
            restoreTakeoverWinSIfNeeded();
            return {
                {"success", false},
                {"error", preConflict.conflictWith},
                {"conflictType", preConflict.conflictType},
                {"conflictWith", preConflict.conflictWith},
                {"safetyLevel", hotkeySafetyLevelToString(safety)},
                {"name", name},
                {"shortcut", previous->def.toString()}
            };
        }
        if (!manager.rebindHotkey(name, *parsed, allowDangerousCommon)) {
            auto conflictInfo = manager.checkConflict(*parsed, name, allowDangerousCommon);
            restoreTakeoverWinSIfNeeded();
            std::string errMsg = conflictInfo.hasConflict && !conflictInfo.conflictWith.empty()
                ? conflictInfo.conflictWith
                : UiI18n::trUtf8("快捷键已被其他程序或系统占用", "Shortcut is occupied by another app or the system");
            return {{"success", false}, {"error", errMsg},
                    {"conflictType", conflictInfo.conflictType},
                    {"conflictWith", conflictInfo.conflictWith},
                    {"safetyLevel", hotkeySafetyLevelToString(safety)},
                    {"name", name}, {"shortcut", previous->def.toString()}};
        }
        if (!ConfigManager::instance().set("/hotkeys/" + name, parsed->toString())) {
            const bool prevDangerous =
                (previous->def.safetyLevel() == HotkeySafetyLevel::DangerousCommon);
            const bool rolledBack = previous->def.isEmpty()
                ? manager.clearHotkey(name)
                : manager.rebindHotkey(name, previous->def, prevDangerous);
            restoreTakeoverWinSIfNeeded();
            if (!rolledBack) {
                LOG_ERROR("快捷键持久化失败且运行时回滚失败: name={}", name);
            }
            return {{"success", false}, {"error", "failed to persist hotkey"},
                    {"name", name}, {"shortcut", previous->def.toString()}};
        }
        HotkeyManager::syncConfirmedDangerousHotkeyConfig(
            name, *parsed, allowDangerousCommon && safety == HotkeySafetyLevel::DangerousCommon);
        bool autoDisabledSpotlightDoubleCtrl = false;
        if (parsed->isDoubleTap() && parsed->modifiers == ModKey::Ctrl) {
            autoDisabledSpotlightDoubleCtrl = manager.yieldExternalDoubleTapIfNeeded(ModKey::Ctrl);
            if (autoDisabledSpotlightDoubleCtrl) {
                MessageBridge::instance().pushEvent(
                    "hotkey:spotlightDoubleCtrlYielded",
                    {{"hotkeyName", name}, {"shortcut", parsed->toString()}});
            }
        }
        syncDomainHotkeyMirror(name, parsed->toString());
        const bool overrideSystemHotkey =
            !parsed->isDoubleTap() &&
            ((static_cast<UINT>(parsed->modifiers) & static_cast<UINT>(ModKey::Win)) != 0);
        return {
            {"success", true},
            {"name", name},
            {"shortcut", parsed->toString()},
            {"autoDisabledSpotlightDoubleCtrl", autoDisabledSpotlightDoubleCtrl},
            {"overrideSystemHotkey", overrideSystemHotkey}
        };
    });
    // 注册原生钩子辅助录键推送通道（捕获 Win+V / Win+E / Win+Shift+S 等系统保留键并零弹窗直推前端）
    KeyboardHook::instance().setNativeCaptureCallback([](const std::string& hotkeyStr) {
        if (hotkeyStr.empty()) {
            return;
        }
        // 二次防污染守卫：仅允许推送合法可解析的热键或动作录制专用单 "Win"，彻底拦截 0xE8 / 0xFC / 0xFF 等脏值
        const bool isValid = (hotkeyStr == "Win") || HotkeyDef::fromString(hotkeyStr).has_value();
        if (!isValid) {
            LOG_WARN("KeyboardHook native capture dropped invalid or reserved shortcut: raw={}", hotkeyStr);
            return;
        }
        MessageBridge::instance().pushEvent("hotkey:nativeKeyCaptured", {{"hotkey", hotkeyStr}});
    });
    bridge.registerHandler("hotkey.setPaused", [](const json& params) -> json {
        const bool paused = params.value("paused", false);
        const bool nativeCapture = paused && params.value("nativeCapture", false);
        const bool allowSystemCombos = nativeCapture && params.value("allowSystemCombos", false);
        const bool pauseMouseHooks = params.value("pauseMouseHooks", paused);
        HotkeyManager::instance().setPaused(paused);
        KeyboardHook::instance().setNativeCaptureActive(nativeCapture, allowSystemCombos);
        MouseHook::instance().setPaused(pauseMouseHooks);
        WindowKitController::instance().setRecordingMuted(pauseMouseHooks);
        return {
            {"success", true},
            {"paused", paused},
            {"nativeCapture", nativeCapture},
            {"allowSystemCombos", allowSystemCombos},
            {"pauseMouseHooks", pauseMouseHooks}
        };
    });
    bridge.registerHandler("hotkey.getExclusions", [](const json&) -> json {
        auto& manager = HotkeyManager::instance();
        json perHotkey = json::object();
        for (const auto& [name, apps] : manager.getAllPerHotkeyExcludedApps()) {
            perHotkey[name] = apps;
        }
        return {
            {"global", manager.getGlobalExcludedApps()},
            {"perHotkey", perHotkey},
            {"fullscreenExempt", sortedStringList(manager.getUserFullscreenExemptHotkeys())}
        };
    });
    bridge.registerHandler("hotkey.getFullscreenPolicy", [](const json&) -> json {
        auto& config = ConfigManager::instance();
        auto& manager = HotkeyManager::instance();
        const auto mode = WinUtils::parseFullscreenPolicyMode(
            config.get<std::string>("/general/fullscreenMode", "smart"));
        WinUtils::setFullscreenPolicyMode(mode);
        return {
            {"fullscreenMode", WinUtils::fullscreenPolicyModeToString(mode)},
            {"suspendScope", static_cast<int>(manager.fullscreenSuspendScope())},
            {"fullscreenSuspended", manager.isFullscreenSuspended()},
            {"captureAutoBypassFullscreen", config.get<bool>("/capture/autoBypassFullscreen", true)},
            {"exemptHotkeys", sortedStringList(manager.getUserFullscreenExemptHotkeys())},
            {"effectiveExemptHotkeys", sortedStringList(manager.getFullscreenExemptHotkeys())}
        };
    });
    bridge.registerHandler("hotkey.setFullscreenExempt", [](const json& params) -> json {
        const std::string name = canonicalHotkeyName(params.value("name", ""));
        if (name.empty()) {
            return {{"success", false}, {"error", "invalid hotkey"}};
        }
        if (!params.contains("exempt") || !params["exempt"].is_boolean()) {
            return {{"success", false}, {"error", "exempt must be boolean"}};
        }
        const bool exempt = params["exempt"].get<bool>();
        auto& manager = HotkeyManager::instance();
        const bool previousUserExempt = manager.isHotkeyUserFullscreenExempt(name);
        manager.setHotkeyUserFullscreenExempt(name, exempt);
        const auto savedList = sortedStringList(manager.getUserFullscreenExemptHotkeys());
        if (!ConfigManager::instance().set("/hotkeys/fullscreenExempt", savedList)) {
            manager.setHotkeyUserFullscreenExempt(name, previousUserExempt);
            return {{"success", false}, {"error", "failed to persist fullscreen exempt"}};
        }
        const bool effectiveExempt = manager.isHotkeyFullscreenExempt(name);
        MessageBridge::instance().pushEvent("hotkeys:changed", {
            {"name", name},
            {"fullscreenExempt", effectiveExempt},
            {"userFullscreenExempt", exempt},
            {"exemptHotkeys", savedList}
        });
        return {
            {"success", true},
            {"name", name},
            {"fullscreenExempt", effectiveExempt},
            {"userFullscreenExempt", exempt},
            {"exemptHotkeys", savedList}
        };
    });
    bridge.registerHandler("hotkey.setForceHook", [](const json& params) -> json {
        const std::string name = canonicalHotkeyName(params.value("name", ""));
        if (name.empty()) {
            return {{"success", false}, {"error", "invalid hotkey"}};
        }
        if (!params.contains("enabled") || !params["enabled"].is_boolean()) {
            return {{"success", false}, {"error", "enabled must be boolean"}};
        }
        const bool enabled = params["enabled"].get<bool>();
        auto& manager = HotkeyManager::instance();
        const auto currentEntries = manager.getAllHotkeys();
        const auto foundIt = std::ranges::find_if(currentEntries, [&name](const auto& e) {
            return e.name == name;
        });
        if (foundIt == currentEntries.end()) {
            return {{"success", false}, {"error", "unknown hotkey"}};
        }
        const bool previous = manager.isForceHookHotkey(name);
        if (!manager.setForceHookHotkey(name, enabled)) {
            return {{"success", false}, {"error", "hotkey_cannot_force_hook"}, {"name", name}};
        }
        const auto savedList = sortedStringList(manager.getForceHookHotkeys());
        if (!ConfigManager::instance().set(std::string(kForceHookHotkeysConfigKey), savedList)) {
            (void)manager.setForceHookHotkey(name, previous);
            return {{"success", false}, {"error", "failed to persist forceHookHotkeys"}};
        }
        bool latestRegistered = false;
        bool latestConflict = false;
        std::string latestConflictType = "none";
        for (const auto& item : manager.getAllHotkeys()) {
            if (item.name == name) {
                latestRegistered = item.registered;
                latestConflict = item.conflict;
                latestConflictType = item.conflictType;
                break;
            }
        }
        MessageBridge::instance().pushEvent("hotkeys:changed", {
            {"name", name},
            {"forceHook", enabled},
            {"forceHookHotkeys", savedList}
        });
        return {
            {"success", true},
            {"name", name},
            {"forceHook", enabled},
            {"registered", latestRegistered},
            {"conflict", latestConflict},
            {"conflictType", latestConflictType},
            {"forceHookHotkeys", savedList}
        };
    });
    bridge.registerHandler("hotkey.setGlobalExclusions", [](const json& params) -> json {
        std::vector<std::string> apps;
        if (params.contains("apps") && params["apps"].is_array()) {
            for (const auto& item : params["apps"]) {
                if (item.is_string()) {
                    apps.push_back(item.get<std::string>());
                }
            }
        }
        auto& manager = HotkeyManager::instance();
        manager.setGlobalExcludedApps(apps);
        const auto saved = manager.getGlobalExcludedApps();
        ConfigManager::instance().mergePatch({
            {"hotkeys", {
                {"appExclusionInitialized", true},
                {"globalExcludedApps", saved}
            }}
        }, "/hotkeys/globalExcludedApps");
        return {{"success", true}, {"apps", saved}};
    });
    bridge.registerHandler("hotkey.setHotkeyExclusions", [](const json& params) -> json {
        const std::string name = canonicalHotkeyName(params.value("name", ""));
        if (name.empty()) {
            return {{"success", false}, {"error", "invalid hotkey"}};
        }
        std::vector<std::string> apps;
        if (params.contains("apps") && params["apps"].is_array()) {
            for (const auto& item : params["apps"]) {
                if (item.is_string()) {
                    apps.push_back(item.get<std::string>());
                }
            }
        }
        auto& manager = HotkeyManager::instance();
        manager.setHotkeyExcludedApps(name, apps);
        json perHotkeyJson = json::object();
        for (const auto& [k, v] : manager.getAllPerHotkeyExcludedApps()) {
            perHotkeyJson[k] = v;
        }
        ConfigManager::instance().set("/hotkeys/appExclusionInitialized", true);
        ConfigManager::instance().set("/hotkeys/perHotkeyExcludedApps", perHotkeyJson);
        return {{"success", true}, {"name", name}, {"apps", manager.getHotkeyExcludedApps(name)}};
    });

    // ── 通用设置与系统交互 ───────────────────────────────────────────────
    bridge.registerHandler("general.getSettings", [](const json&) -> json {
        auto& config = ConfigManager::instance();
        bool autoStart = false;
        if (config.has("/general/autoStart")) {
            const bool desiredAutoStart = config.get<bool>("/general/autoStart", false);
            if (desiredAutoStart) {
                autoStart = getCachedAutoStart();
                if (!autoStart) {
                    LOG_WARN("AutoStart is enabled in settings but its OS registration is missing; recreating it.");
                    autoStart = setAutoStart(true);
                    if (autoStart) LOG_INFO("Missing AutoStart registration recreated successfully.");
                    else LOG_ERROR("Failed to recreate missing AutoStart registration.");
                }
            }
        } else {
            // Migrate installations that predate the persisted /general/autoStart key.
            autoStart = getCachedAutoStart();
        }
        const auto parsedFullscreenMode = WinUtils::parseFullscreenPolicyMode(
            config.get<std::string>("/general/fullscreenMode", "smart"));
        WinUtils::setFullscreenPolicyMode(parsedFullscreenMode);
        const auto region = regions::snapshot(config.get<std::string>("/general/regionPreference", "auto"),
                                              UiI18n::getEffectiveLanguageTag());
        return {
            {"autoStart", autoStart},
            {"regionPreference", region.preference},
            {"automaticRegion", region.automaticRegion},
            {"resolvedRegion", region.resolved()},
            {"runAsAdmin", config.get<bool>("/general/runAsAdmin", true)},
            {"elevated", WinUtils::isCurrentProcessElevated()},
            {"minimizeToTray", config.get<bool>("/general/minimizeToTray", true)},
            {"checkUpdates", config.get<bool>("/general/checkUpdates", true)},
            {"autoDownloadUpdates", config.get<bool>("/general/autoDownloadUpdates", true)},
            {"receiveBetaUpdates", config.get<bool>("/general/receiveBetaUpdates", false)},
            {"updateMirrorEnabled", config.get<bool>("/general/updateMirrorEnabled", true)},
            {"anonymousUpdatePing", config.get<bool>("/general/anonymousUpdatePing", true)},
            {"showChangelogOnUpdate", config.get<bool>("/general/showChangelogOnUpdate", true)},
            {"autoReleaseSettingsMemory", config.get<bool>("/general/autoReleaseSettingsMemory", true)},
            {"gpuiMemoryPolicy", config.get<std::string>("/general/gpuiMemoryPolicy", currentDefaultGpuiMemoryPolicyId())},
            {"fullscreenMode", WinUtils::fullscreenPolicyModeToString(parsedFullscreenMode)},
            {"keycastEnabled", config.get<bool>("/general/keycastEnabled", true)},
            {"showOnboarding", config.get<bool>("/general/showOnboarding", false)},
            {"isPortableMode", WinUtils::isPortableMode()},
            {"dataDirectory", WinUtils::pathToUtf8(WinUtils::getAppDataDirectory())},
            {"defaultDataDirectory", WinUtils::pathToUtf8(WinUtils::getDefaultStandardDataDirectory())},
            {"isCustomDataDir", WinUtils::isUsingCustomDataDirectory()},
            {"customDataDirFallbackActive", WinUtils::isCustomDataDirectoryFallbackActive()},
            {"configuredCustomDataDirectory", []() -> std::string {
                if (WinUtils::isPortableMode()) {
                    return {};
                }
                const auto configured = WinUtils::readConfiguredCustomDataDirectory();
                return configured.has_value() ? WinUtils::pathToUtf8(*configured) : std::string{};
            }()},
            {"language", config.get<std::string>("/general/language", "auto")},
            {"systemLanguage", UiI18n::getSystemLanguageTag()},
            {"rawSystemLanguage", UiI18n::getRawSystemLocaleTag()},
            {"resolvedLanguage", UiI18n::getEffectiveLanguageTag()},
            {"activeCustomPackId", UiI18n::getActiveCustomPackId()},
            {"isRtl", UiI18n::isEffectiveLanguageRtl()},
            {"fontFamily", config.get<std::string>("/general/fontFamily", "auto")},
            {"uiScale", dpi::normalizeUiScaleSetting(config.get<std::string>("/general/uiScale", "auto"))},
            {"logLevel", config.get<std::string>("/general/logLevel", tools3000::core::Logger::kDefaultLogLevel)},
            {"logRetentionDays", config.get<uint32_t>("/general/logRetentionDays", 7)},
            {"theme", config.get<std::string>("/general/theme", "system")},
            {"dark", NativeThemePalette::isEffectiveDarkMode()},
            {"accentColor", config.get<std::string>("/general/accentColor", "blue")},
            {"surfaceMaterial", config.get<std::string>("/general/surfaceMaterial", "mica")},
            {"trayIconTheme", config.get<std::string>("/general/trayIconTheme", "system")},
            {"trayLeftClickAction", normalizeTrayLeftClickAction(config.get<std::string>("/general/trayLeftClickAction", std::string(kDefaultTrayLeftClickAction)))},
            {"trayLeftClickFeature", normalizeTrayLeftClickFeature(config.get<std::string>("/general/trayLeftClickFeature", std::string(kDefaultTrayLeftClickFeature)))},
            {"seasonalDecorations", readSeasonalDecorationsSetting()},
            {"seasonalMotionMode", readSeasonalMotionModeSetting()},
            {"seasonalPreviewTheme", readSeasonalPreviewThemeSetting()},
        };
    });
    bridge.registerHandler("general.getFileManagerConfig", [](const json& params) -> json {
        const bool forceRefresh = params.is_object() && params.value("forceRefresh", false);
        return FileManagerLauncher::getConfigAndDetectedJson(forceRefresh);
    });
    bridge.registerHandler("general.getPrivacyPingPreview", [](const json&) -> json {
        const auto parsed = json::parse(
            UpdateChecker::instance().getPrivacyPingPreviewJsonString(), nullptr, false);
        if (parsed.is_discarded() || !parsed.is_object()) {
            return {{"success", false}};
        }
        return parsed;
    });
    bridge.registerHandler("general.getAutoThemeState", [](const json&) -> json {
        return AutoThemeScheduler::instance().getStateJson();
    });
    bridge.registerHandler("general.updateAutoThemeSettings", [](const json& params) -> json {
        return AutoThemeScheduler::instance().updateSettingsFromJson(params);
    });
    bridge.registerHandler("general.applyAutoThemeNow", [](const json& params) -> json {
        return AutoThemeScheduler::instance().applyNowFromJson(params);
    });
    bridge.registerHandler("general.updateFileManagerConfig", [](const json& params) -> json {
        return FileManagerLauncher::updateConfigFromJson(params);
    });
    bridge.registerHandler("general.browseFileManagerExe", [](const json&) -> json {
        FileDialogRequest req;
        req.mode = FileDialogMode::OpenFile;
        req.title = trW(L"选择第三方文件管理器可执行程序", L"Select Third-Party File Manager Executable");
        req.filters.push_back({trW(L"可执行程序 (*.exe)", L"Executables (*.exe)"), L"*.exe"});
        req.defaultExtension = L"exe";
        const auto res = OutOfProcessFileDialog::show(req);
        if (!res.accepted || res.selectedPath.empty()) {
            return {{"accepted", false}};
        }
        return {
            {"accepted", true},
            {"exePath", WinUtils::pathToUtf8(res.selectedPath.lexically_normal())}
        };
    });
    bridge.registerHandler("general.testFileManager", [](const json&) -> json {
        const auto testDir = WinUtils::getAppDataDirectory();
        const auto res = FileManagerLauncher::testConfiguredManager(testDir.wstring());
        return {
            {"success", res.success},
            {"path", res.path},
            {"resolvedId", res.resolvedId},
            {"displayName", res.displayName},
            {"exePath", res.exePath},
            {"args", res.args},
            {"errorCode", res.errorCode},
        };
    });
    bridge.registerHandler("autoStart.set", [](const json& params) -> json {
        bool enabled = params.value("enabled", params.value("autoStart", false));
        bool success = setAutoStart(enabled);
        if (success) {
            ConfigManager::instance().set("/general/autoStart", enabled);
        }
        return {{"success", success}, {"enabled", enabled}};
    });
    bridge.registerHandler("autoStart.get", [](const json&) -> json {
        return {{"enabled", getCachedAutoStart()}};
    });
    bridge.registerHandler("general.updateSettings", [](const json& params) -> json {
        static const std::unordered_set<std::string> boolKeys = {
            "autoStart", "runAsAdmin", "minimizeToTray", "checkUpdates", "autoDownloadUpdates", "receiveBetaUpdates", "updateMirrorEnabled", "anonymousUpdatePing", "showChangelogOnUpdate", "autoReleaseSettingsMemory", "keycastEnabled", "showOnboarding"
        };
        static const std::unordered_set<std::string> themes = {"system", "light", "dark"};
        static const std::unordered_set<std::string> trayIconThemes = {"system", "auto", "light", "dark", "color"};
        static const std::unordered_set<std::string> logLevels = {"trace", "debug", "info", "warn", "error"};
        static const std::unordered_set<std::string> fontFamilies = {
            "auto", "noto-sans-sc", "harmony-sans", "yahei", "pingfang", "system"
        };
        static const std::unordered_set<std::string> fullscreenModes = {
            "smart", "strict_all", "gesture_only", "off"
        };
        static const std::unordered_set<std::string> readOnlyKeys = {
            "elevated", "isPortableMode", "dataDirectory", "defaultDataDirectory",
            "isCustomDataDir", "customDataDirFallbackActive", "configuredCustomDataDirectory",
            "activeCustomPackId", "isRtl",
            "systemLanguage", "rawSystemLanguage", "resolvedLanguage", "automaticRegion", "resolvedRegion"
        };
        static const std::unordered_set<std::string> accents = {
            "violet", "cyan", "amber", "blue", "mint", "coral", "emerald", "rose"
        };
        static const std::unordered_set<std::string> surfaceMaterials = {
            "mica", "mica_alt", "acrylic", "solid", "warm"
        };
        static const std::unordered_set<std::string> gpuiMemoryPolicies = {
            "auto_exit", "warm_standby"
        };
        if (!params.is_object() || params.empty()) {
            return {{"success", false}, {"error", "no settings supplied"}};
        }
        auto& config = ConfigManager::instance();
        const bool previousAutoStart = config.get<bool>("/general/autoStart", false);
        const bool previousReceiveBeta = config.get<bool>("/general/receiveBetaUpdates", false);
        json sanitizedPatch = json::object();
        for (const auto& [key, value] : params.items()) {
            if (readOnlyKeys.contains(key)) {
                continue;
            }
            if (boolKeys.contains(key) && !value.is_boolean()) {
                return {{"success", false}, {"error", key + " must be boolean"}};
            }
            if (key == "theme" && (!value.is_string() || !themes.contains(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid theme"}};
            }
            if (key == "trayIconTheme" && (!value.is_string() || !trayIconThemes.contains(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid tray icon theme"}};
            }
            if (key == "trayLeftClickAction" && (!value.is_string() || !isValidTrayLeftClickAction(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid tray left click action"}};
            }
            if (key == "trayLeftClickFeature" && (!value.is_string() || !isValidTrayLeftClickFeature(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid tray left click feature"}};
            }
            if (key == "accentColor" &&
                (!value.is_string() ||
                 (!accents.contains(value.get<std::string>()) &&
                  !isValidHexColor(value.get<std::string>())))) {
                return {{"success", false}, {"error", "invalid accent color"}};
            }
            if (key == "surfaceMaterial" &&
                (!value.is_string() || !surfaceMaterials.contains(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid surface material"}};
            }
            if (key == "gpuiMemoryPolicy" &&
                (!value.is_string() || !gpuiMemoryPolicies.contains(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid gpui memory policy"}};
            }
            if (key == "logLevel" && (!value.is_string() || !logLevels.contains(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid log level"}};
            }
            if (key == "regionPreference" && (!value.is_string() || !regions::isPreference(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid region preference"}};
            }
            if (key == "language" && (!value.is_string() ||
                value.get<std::string>().empty() ||
                !UiI18n::isSupportedLanguageSetting(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid language"}};
            }
            if (key == "fontFamily" && (!value.is_string() ||
                !fontFamilies.contains(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid font family"}};
            }
            if (key == "uiScale" && (!value.is_string() ||
                !dpi::isValidUiScaleSetting(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid ui scale"}};
            }
            if (key == "fullscreenMode" && (!value.is_string() ||
                !fullscreenModes.contains(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid fullscreen mode"}};
            }
            if (key == "logRetentionDays") {
                if (!value.is_number_integer() || value.get<int64_t>() < 0 || value.get<int64_t>() > 3650) {
                    return {{"success", false}, {"error", "invalid log retention days"}};
                }
            }
            if (key == "seasonalDecorations") {
                if (!value.is_boolean() &&
                    (!value.is_string() || !isValidSeasonalDecorationsSetting(value.get<std::string>()))) {
                    return {{"success", false}, {"error", "invalid seasonal decorations setting"}};
                }
            }
            if (key == "seasonalMotionMode" &&
                (!value.is_string() || !isValidSeasonalMotionModeSetting(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid seasonal motion mode"}};
            }
            if (key == "seasonalPreviewTheme" &&
                (!value.is_string() || !isValidSeasonalPreviewThemeSetting(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid seasonal preview theme"}};
            }
            if (!boolKeys.contains(key) && key != "theme" && key != "accentColor" && key != "surfaceMaterial" && key != "gpuiMemoryPolicy" && key != "logLevel" && key != "language" && key != "regionPreference" && key != "fontFamily" && key != "uiScale" && key != "trayIconTheme" && key != "trayLeftClickAction" && key != "trayLeftClickFeature" && key != "logRetentionDays" && key != "fullscreenMode" && key != "seasonalDecorations" && key != "seasonalMotionMode" && key != "seasonalPreviewTheme") {
                return {{"success", false}, {"error", "unsupported setting: " + key}};
            }
            if (key == "uiScale" && value.is_string()) {
                sanitizedPatch[key] = dpi::normalizeUiScaleSetting(value.get<std::string>());
            } else if (key == "seasonalDecorations") {
                sanitizedPatch[key] = value.is_boolean()
                    ? (value.get<bool>() ? "auto" : "off")
                    : normalizeSeasonalDecorationsSetting(value.get<std::string>());
            } else if (key == "seasonalMotionMode" && value.is_string()) {
                sanitizedPatch[key] = normalizeSeasonalMotionModeSetting(value.get<std::string>());
            } else if (key == "seasonalPreviewTheme" && value.is_string()) {
                sanitizedPatch[key] = normalizeSeasonalPreviewThemeSetting(value.get<std::string>());
            } else if (key == "accentColor" && value.is_string()) {
                const std::string raw = value.get<std::string>();
                if (raw == "emerald") {
                    sanitizedPatch[key] = "mint";
                } else if (raw == "rose") {
                    sanitizedPatch[key] = "coral";
                } else {
                    sanitizedPatch[key] = value;
                }
            } else {
                sanitizedPatch[key] = value;
            }
        }
        if (sanitizedPatch.empty()) {
            return {{"success", true}};
        }
        if (sanitizedPatch.contains("autoStart") && !setAutoStart(sanitizedPatch["autoStart"].get<bool>())) {
            return {{"success", false}, {"error", "failed to update auto-start"}};
        }
        if (sanitizedPatch.contains("showOnboarding")) {
            const bool showOb = sanitizedPatch["showOnboarding"].get<bool>();
            config.set<bool>("/app/onboardingCompleted", !showOb);
        }
        if (sanitizedPatch.contains("language")) {
            const std::string newLang = sanitizedPatch["language"].get<std::string>();
            sanitizedPatch["languageExplicit"] = !UiI18n::isFollowSystemSetting(newLang);
        }
        const bool saved = config.mergePatch({{"general", sanitizedPatch}}, "/general");
        if (!saved) {
            if (sanitizedPatch.contains("autoStart")) setAutoStart(previousAutoStart);
            return {{"success", false}, {"error", "failed to persist settings"}};
        }
        if (sanitizedPatch.contains("fullscreenMode")) {
            WinUtils::setFullscreenPolicyMode(
                WinUtils::parseFullscreenPolicyMode(sanitizedPatch["fullscreenMode"].get<std::string>()));
            syncFullscreenRuntimeState();
        }
        if (sanitizedPatch.contains("gpuiMemoryPolicy")) {
            EventBus::instance().publish(ConfigChangedEvent{
                "/general/gpuiMemoryPolicy",
                sanitizedPatch["gpuiMemoryPolicy"].get<std::string>()
            });
        }
        if (sanitizedPatch.contains("language")) {
            const std::string newLang = sanitizedPatch["language"].get<std::string>();
            UiI18n::setConfiguredLanguage(newLang);
            Logger::setLanguage(newLang);
            const auto shellCfg = ShellIntegrationManager::readConfigState();
            if (shellCfg.searchFolder || shellCfg.pinImage || shellCfg.ocrImage ||
                shellCfg.fileLocksmith || shellCfg.picasaViewer ||
                shellCfg.quickLookPreview || shellCfg.dialogAddFavorite) {
                (void)ShellIntegrationManager::syncAllForConfig(shellCfg);
            }
        }
        if (sanitizedPatch.contains("logLevel")) applyLogLevel(sanitizedPatch["logLevel"].get<std::string>());
        if (sanitizedPatch.contains("logRetentionDays")) {
            Logger::setRetentionDays(sanitizedPatch["logRetentionDays"].get<uint32_t>());
        }
        if (sanitizedPatch.contains("uiScale")) {
            WinUtils::setUiScalePreference(sanitizedPatch["uiScale"].get<std::string>());
        }
        if (sanitizedPatch.contains("theme") || sanitizedPatch.contains("accentColor") ||
            sanitizedPatch.contains("surfaceMaterial") ||
            sanitizedPatch.contains("trayIconTheme") || sanitizedPatch.contains("fontFamily") ||
            sanitizedPatch.contains("uiScale")) {
            const std::string effectiveTheme = config.get<std::string>("/general/theme", "system");
            WinUtils::applyNativeMenuTheme(effectiveTheme);
            EventBus::instance().publish(ThemeChangedEvent{
                effectiveTheme,
                config.get<std::string>("/general/accentColor", "blue"),
                config.get<std::string>("/general/trayIconTheme", "system")
            });
        }
        if (sanitizedPatch.contains("theme") || sanitizedPatch.contains("accentColor") ||
            sanitizedPatch.contains("surfaceMaterial") ||
            sanitizedPatch.contains("trayIconTheme") || sanitizedPatch.contains("language") ||
            sanitizedPatch.contains("fontFamily") || sanitizedPatch.contains("uiScale")) {
            // 实时同步主题、动态强调色、表面材质、界面缩放与界面语种至全部原生引擎，确保毫秒级联动
            broadcastAppearanceChangedEvent(true);
        } else if (sanitizedPatch.contains("seasonalDecorations") ||
                   sanitizedPatch.contains("seasonalMotionMode") ||
                   sanitizedPatch.contains("seasonalPreviewTheme")) {
            broadcastAppearanceChangedEvent(false);
        }
        const bool betaChannelChanged = sanitizedPatch.contains("receiveBetaUpdates") &&
            (sanitizedPatch["receiveBetaUpdates"].get<bool>() != previousReceiveBeta);
        if (sanitizedPatch.contains("checkUpdates") ||
            sanitizedPatch.contains("autoDownloadUpdates") ||
            betaChannelChanged) {
            UpdateChecker::instance().onSettingsChanged(
                config.get<bool>("/general/checkUpdates", true),
                config.get<bool>("/general/autoDownloadUpdates", true),
                betaChannelChanged);
        }
        return {{"success", true}};
    });

    // ── 空格快速预览第三方文件管理器 / 桌面整理 / 对话框与右键适配配置 (OCP 策略开关) ────
    bridge.registerHandler("quicklook.getSettings", [](const json&) -> json {
        auto& cfg = ConfigManager::instance();
        const bool fileDialog = cfg.get<bool>("/quickLook/adapters/fileDialog", true);
        const bool tc = cfg.get<bool>("/quickLook/adapters/totalCommander", true);
        const bool coodesker = cfg.get<bool>("/quickLook/adapters/coodesker", true);
        const bool oneCommander = cfg.get<bool>("/quickLook/adapters/oneCommander", true);
        const bool arke = cfg.get<bool>("/quickLook/adapters/arke", true);
        const bool directoryOpus = cfg.get<bool>("/quickLook/adapters/directoryOpus", true);
        const bool xyplorer = cfg.get<bool>("/quickLook/adapters/xyplorer", true);
        const bool desktop360 = cfg.get<bool>("/quickLook/adapters/desktop360", true);
        const bool contextMenuPreview = ShellIntegrationManager::isActionRegisteredInRegistry(
            ShellContextAction::QuickLookPreview);
        return {
            {"success", true},
            {"adapters", {
                {"fileDialog", fileDialog},
                {"totalCommander", tc},
                {"coodesker", coodesker},
                {"oneCommander", oneCommander},
                {"arke", arke},
                {"directoryOpus", directoryOpus},
                {"xyplorer", xyplorer},
                {"desktop360", desktop360},
                {"contextMenuPreview", contextMenuPreview},
            }}
        };
    });
    bridge.registerHandler("quicklook.updateSettings", [](const json& params) -> json {
        if (!params.is_object()) {
            return {{"success", false}, {"error", "invalid quicklook settings"}};
        }
        auto& cfg = ConfigManager::instance();
        const json& src = (params.contains("adapters") && params["adapters"].is_object())
            ? params["adapters"]
            : params;
        QuickLookAdapterSettings next = QuickLookSelectionRegistry::instance().getAdapterSettings();
        if (src.contains("fileDialog")) {
            if (!src["fileDialog"].is_boolean()) {
                return {{"success", false}, {"error", "fileDialog must be boolean"}};
            }
            next.fileDialog = src["fileDialog"].get<bool>();
            cfg.set<bool>("/quickLook/adapters/fileDialog", next.fileDialog);
        }
        if (src.contains("totalCommander")) {
            if (!src["totalCommander"].is_boolean()) {
                return {{"success", false}, {"error", "totalCommander must be boolean"}};
            }
            next.totalCommander = src["totalCommander"].get<bool>();
            cfg.set<bool>("/quickLook/adapters/totalCommander", next.totalCommander);
        }
        if (src.contains("coodesker")) {
            if (!src["coodesker"].is_boolean()) {
                return {{"success", false}, {"error", "coodesker must be boolean"}};
            }
            next.coodesker = src["coodesker"].get<bool>();
            cfg.set<bool>("/quickLook/adapters/coodesker", next.coodesker);
        }
        if (src.contains("oneCommander")) {
            if (!src["oneCommander"].is_boolean()) {
                return {{"success", false}, {"error", "oneCommander must be boolean"}};
            }
            next.oneCommander = src["oneCommander"].get<bool>();
            cfg.set<bool>("/quickLook/adapters/oneCommander", next.oneCommander);
        }
        if (src.contains("arke")) {
            if (!src["arke"].is_boolean()) {
                return {{"success", false}, {"error", "arke must be boolean"}};
            }
            next.arke = src["arke"].get<bool>();
            cfg.set<bool>("/quickLook/adapters/arke", next.arke);
        }
        if (src.contains("directoryOpus")) {
            if (!src["directoryOpus"].is_boolean()) {
                return {{"success", false}, {"error", "directoryOpus must be boolean"}};
            }
            next.directoryOpus = src["directoryOpus"].get<bool>();
            cfg.set<bool>("/quickLook/adapters/directoryOpus", next.directoryOpus);
        }
        if (src.contains("xyplorer")) {
            if (!src["xyplorer"].is_boolean()) {
                return {{"success", false}, {"error", "xyplorer must be boolean"}};
            }
            next.xyplorer = src["xyplorer"].get<bool>();
            cfg.set<bool>("/quickLook/adapters/xyplorer", next.xyplorer);
        }
        if (src.contains("desktop360")) {
            if (!src["desktop360"].is_boolean()) {
                return {{"success", false}, {"error", "desktop360 must be boolean"}};
            }
            next.desktop360 = src["desktop360"].get<bool>();
            cfg.set<bool>("/quickLook/adapters/desktop360", next.desktop360);
        }
        bool contextMenuPreview = ShellIntegrationManager::isActionRegisteredInRegistry(
            ShellContextAction::QuickLookPreview);
        if (src.contains("contextMenuPreview")) {
            if (!src["contextMenuPreview"].is_boolean()) {
                return {{"success", false}, {"error", "contextMenuPreview must be boolean"}};
            }
            const bool wantMenu = src["contextMenuPreview"].get<bool>();
            if (!ShellIntegrationManager::setActionEnabled(ShellContextAction::QuickLookPreview, wantMenu)) {
                return {{"success", false}, {"error", "failed to sync quicklook explorer context menu"}};
            }
            contextMenuPreview = wantMenu;
        }
        QuickLookSelectionRegistry::instance().setAdapterSettings(next);
        return {
            {"success", true},
            {"adapters", {
                {"fileDialog", next.fileDialog},
                {"totalCommander", next.totalCommander},
                {"coodesker", next.coodesker},
                {"oneCommander", next.oneCommander},
                {"arke", next.arke},
                {"directoryOpus", next.directoryOpus},
                {"xyplorer", next.xyplorer},
                {"desktop360", next.desktop360},
                {"contextMenuPreview", contextMenuPreview},
            }}
        };
    });

    // ── 自定义单文件语言包 (*.t3klang.json) 导出 / 校验 / 导入 / 热覆盖 ────

    bridge.registerAsyncHostHandler("capture.browseDirectory", [](const json&) -> json {
        const auto selected = choosePath(false, true);
        return selected ? json(WinUtils::wstringToUtf8(selected->wstring())) : json(nullptr);
    });
    bridge.registerAsyncHostHandler("search.browseExcludeDirectory", [](const json&) -> json {
        const auto selected = choosePath(false, true);
        return selected ? json(WinUtils::wstringToUtf8(selected->wstring())) : json(nullptr);
    });
    bridge.registerAsyncHostHandler("search.browseLocalLaunchTarget", [](const json&) -> json {
        const bool zh = isUiLanguageChinese();
        FileDialogRequest req{};
        req.mode = FileDialogMode::OpenFile;
        req.title = trWCstrFor(zh, L"选择本地程序、快捷方式或文件", L"Select Local Program, Shortcut, or File");
        req.dontAddToRecent = true;
        // 关键：严禁解引用 .lnk，完整保留快捷方式本身的路径与启动参数 (#215 / #342)
        req.dereferenceLinks = false;
        req.filters = {
            {trWCstrFor(zh, L"程序与快捷方式 (*.exe;*.lnk;*.bat;*.cmd;*.url;*.msc)",
                        L"Programs & Shortcuts (*.exe;*.lnk;*.bat;*.cmd;*.url;*.msc)"),
             L"*.exe;*.lnk;*.bat;*.cmd;*.url;*.msc"},
            {trWCstrFor(zh, L"所有文件 (*.*)", L"All Files (*.*)"), L"*.*"},
        };
        const auto res = OutOfProcessFileDialog::show(req);
        if (!res.accepted || res.selectedPath.empty()) {
            return json(nullptr);
        }
        return json(WinUtils::wstringToUtf8(res.selectedPath.wstring()));
    });
    bridge.registerAsyncHostHandler("capture.openSaveDirectory", [](const json& params) -> json {
        auto trimWs = [](std::string s) {
            while (!s.empty() && static_cast<unsigned char>(s.front()) <= 0x20) {
                s.erase(s.begin());
            }
            while (!s.empty() && static_cast<unsigned char>(s.back()) <= 0x20) {
                s.pop_back();
            }
            return s;
        };

        const std::string kind = params.value("kind", "capture");
        std::string dirUtf8 = trimWs(params.value("path", ""));
        auto& cfg = ConfigManager::instance();
        if (dirUtf8.empty()) {
            if (kind == "recording") {
                dirUtf8 = trimWs(cfg.get<std::string>("/recording/saveDirectory", ""));
                if (dirUtf8.empty()) {
                    dirUtf8 = trimWs(cfg.get<std::string>("/recording/savePath", ""));
                }
            } else {
                dirUtf8 = trimWs(cfg.get<std::string>("/capture/saveDirectory", ""));
                if (dirUtf8.empty()) {
                    dirUtf8 = trimWs(cfg.get<std::string>("/capture/savePath", ""));
                }
            }
        }

        std::filesystem::path targetDir;
        if (!dirUtf8.empty()) {
            targetDir = std::filesystem::path(WinUtils::utf8ToWstring(dirUtf8));
        } else if (kind == "recording") {
            targetDir = WinUtils::getAppDataDirectory() / L"Recordings";
        } else {
            targetDir = WinUtils::getAppDataDirectory() / L"Screenshots";
        }

        std::error_code ec;
        std::filesystem::create_directories(targetDir, ec);
        const std::string resolvedUtf8 = WinUtils::wstringToUtf8(targetDir.wstring());
        if (ec && !std::filesystem::exists(targetDir, ec)) {
            return {
                {"success", false},
                {"path", resolvedUtf8},
                {"error", tools3000::core::trUtf8Cstr("无法创建保存目录", "Failed to create save directory")}
            };
        }

        if (params.value("dryRun", false)) {
            return {{"success", true}, {"path", resolvedUtf8}};
        }

        const HINSTANCE hInst = ShellExecuteW(
            nullptr, L"open", targetDir.wstring().c_str(), nullptr, nullptr, SW_SHOWNORMAL);
        const bool ok = reinterpret_cast<INT_PTR>(hInst) > 32;
        if (!ok) {
            return {
                {"success", false},
                {"path", resolvedUtf8},
                {"error", tools3000::core::trUtf8Cstr("无法打开保存目录", "Failed to open save directory")}
            };
        }
        return {{"success", true}, {"path", resolvedUtf8}};
    });

    bridge.registerHostHandler("app.checkForUpdates", [](const json&) -> json {
        const bool started = UpdateChecker::instance().checkAsync(true);
        return {{"success", true}, {"started", started}};
    });
    bridge.registerHostHandler("app.getUpdateState", [](const json&) -> json {
        auto state = json::parse(UpdateChecker::instance().getStateJsonString(), nullptr, false);
        if (!state.is_object()) state = json::object();
        state["success"] = true;
        return state;
    });
    bridge.registerHostHandler("tray.getSnapshot", [&bridge](const json&) -> json {
        auto safeCall = [&bridge](const std::string& method, const json& params = json::object()) -> json {
            if (!bridge.hasHandler(method)) return json::object();
            try {
                return bridge.invokeHandler(method, params);
            } catch (...) {
                return json::object();
            }
        };
        return {
            {"success", true},
            {"general", safeCall("general.getSettings")},
            {"plugins", safeCall("plugins.getAll")},
            {"hotkeys", safeCall("hotkey.getAll")},
            {"updateState", safeCall("app.getUpdateState")},
            {"gestureState", safeCall("gesture.getState")},
            {"pinGroups", safeCall("capture.pinGroupControl", {{"action", "status"}})},
            {"remoteSettings", safeCall("remote.getSettings")},
            {"screenAnnotator", safeCall("screenAnnotator.getSettings")},
        };
    });
    bridge.registerHostHandler("app.downloadUpdate", [](const json&) -> json {
        const bool started = UpdateChecker::instance().downloadUpdateAsync();
        auto state = json::parse(UpdateChecker::instance().getStateJsonString(), nullptr, false);
        if (!state.is_object()) state = json::object();
        state["success"] = true;
        state["started"] = started;
        return state;
    });
    bridge.registerHostHandler("app.installUpdate", [](const json&) -> json {
        std::string err;
        const bool ok = UpdateChecker::instance().installDownloadedUpdate(err);
        return {{"success", ok}, {"cancelled", err == "cancelled"}, {"error", err}};
    });
    bridge.registerHostHandler("app.dismissUpdate", [](const json&) -> json {
        const bool dismissed = UpdateChecker::instance().dismissCurrentUpdate();
        auto state = json::parse(UpdateChecker::instance().getStateJsonString(), nullptr, false);
        if (!state.is_object()) state = json::object();
        state["success"] = true;
        state["dismissedAction"] = dismissed;
        return state;
    });
    bridge.registerHostHandler("app.getChangelogState", [](const json&) -> json {
        auto state = json::parse(UpdateChecker::instance().getChangelogStateJsonString(), nullptr, false);
        if (!state.is_object()) state = json::object();
        state["success"] = true;
        return state;
    });
    bridge.registerHostHandler("app.markChangelogSeen", [](const json&) -> json {
        const bool saved = UpdateChecker::instance().markChangelogSeen();
        auto state = json::parse(UpdateChecker::instance().getChangelogStateJsonString(), nullptr, false);
        if (!state.is_object()) state = json::object();
        state["success"] = saved;
        return state;
    });
    bridge.registerAsyncHostHandler("app.openPreUpgradeBackupDir", [](const json& params) -> json {
        const std::filesystem::path targetDir = UpdateChecker::resolveLatestPreUpgradeBackupDir();
        std::error_code ec;
        std::filesystem::create_directories(targetDir, ec);
        const std::string resolvedUtf8 = WinUtils::pathToUtf8(targetDir);
        if (ec && !std::filesystem::exists(targetDir, ec)) {
            return {
                {"ok", false},
                {"success", false},
                {"path", resolvedUtf8},
                {"error", "failed_to_create_backup_dir"}
            };
        }
        if (params.is_object() && params.value("dryRun", false)) {
            return {{"ok", true}, {"success", true}, {"path", resolvedUtf8}};
        }
        const bool opened = WinUtils::openDirectory(targetDir.wstring());
        if (!opened) {
            return {
                {"ok", false},
                {"success", false},
                {"path", resolvedUtf8},
                {"error", "failed_to_open_backup_dir"}
            };
        }
        return {{"ok", true}, {"success", true}, {"path", resolvedUtf8}};
    });

    auto buildStarPromptStateJson = []() -> json {
        auto& cfg = ConfigManager::instance();
        const int64_t nowUnix = static_cast<int64_t>(
            std::chrono::system_clock::to_time_t(std::chrono::system_clock::now()));
        const auto engagement = StatsManager::instance().getLocalEngagementSnapshot();
        const int cfgActiveDays = cfg.get<int>(kStarPromptActiveDaysConfigKey, 0);
        const uint64_t cfgCoreActions = cfg.get<uint64_t>(kStarPromptCoreActionsConfigKey, 0ULL);

        bool rolloutHalted = false;
        const auto updState = json::parse(UpdateChecker::instance().getStateJsonString(), nullptr, false);
        if (updState.is_object()) {
            rolloutHalted = updState.value("rolloutHalted", false);
        }

        StarPromptPolicyInput in{};
        in.nowUnix = nowUnix;
        in.firstSeenUnix = cfg.get<int64_t>("/app/firstSeenUnix", 0);
        in.activeDays = (std::max)(engagement.activeDays, cfgActiveDays);
        in.coreActionCount = (std::max)(engagement.coreActionCount, cfgCoreActions);
        in.checkUpdatesEnabled = cfg.get<bool>("/general/checkUpdates", true);
        in.rolloutHalted = rolloutHalted;
        in.lastUpdateErrorUnix = cfg.get<int64_t>(kStarPromptLastUpdateErrorUnixConfigKey, 0);
        in.lastBugFeedbackUnix = cfg.get<int64_t>(kStarPromptLastBugFeedbackUnixConfigKey, 0);
        in.state = cfg.get<std::string>(kStarPromptStateConfigKey, "");
        in.snoozeCount = cfg.get<int>(kStarPromptSnoozeCountConfigKey, 0);
        in.lastSnoozedUnix = cfg.get<int64_t>(kStarPromptLastSnoozedUnixConfigKey, 0);

        const auto dec = evaluateStarPromptPolicy(in);
        return {
            {"success", true},
            {"shouldShowBanner", dec.shouldShowBanner},
            {"eligibleByUsage", dec.eligibleByUsage},
            {"installedDays", dec.installedDays},
            {"activeDays", dec.activeDays},
            {"coreActionCount", dec.coreActionCount},
            {"canSnoozeAgain", dec.canSnoozeAgain},
            {"state", dec.normalizedState},
            {"suppressionReason", dec.suppressionReason},
            {"repoUrl", kStarPromptGitHubRepoUrl},
        };
    };

    bridge.registerHostHandler("app.getStarPromptState", [buildStarPromptStateJson](const json&) -> json {
        return buildStarPromptStateJson();
    });

    bridge.registerHostHandler("app.respondStarPrompt", [buildStarPromptStateJson](const json& params) -> json {
        const std::string action = params.is_object() ? params.value("action", "") : std::string{};
        auto& cfg = ConfigManager::instance();
        const int64_t nowUnix = static_cast<int64_t>(
            std::chrono::system_clock::to_time_t(std::chrono::system_clock::now()));
        if (action == "star" || action == "completed") {
            cfg.set<std::string>(kStarPromptStateConfigKey, "completed");
            (void)cfg.flush();
        } else if (action == "snooze") {
            const int prevCount = (std::max)(0, cfg.get<int>(kStarPromptSnoozeCountConfigKey, 0));
            const int nextCount = prevCount + 1;
            cfg.set<int>(kStarPromptSnoozeCountConfigKey, nextCount);
            cfg.set<int64_t>(kStarPromptLastSnoozedUnixConfigKey, nowUnix);
            cfg.set<std::string>(
                kStarPromptStateConfigKey,
                nextCount >= kStarPromptMaxShows ? "dismissed" : "snoozed");
            (void)cfg.flush();
        } else if (action == "dismiss") {
            cfg.set<std::string>(kStarPromptStateConfigKey, "dismissed");
            (void)cfg.flush();
        } else {
            return {{"success", false}, {"error", "invalid_action"}};
        }
        auto out = buildStarPromptStateJson();
        out["action"] = action;
        return out;
    });

    // 注册待办 AI 通用大模型异步解析/拆解 IPC（复用翻译 DPAPI 槽位，零重复配置）
    tools3000::core::translate::registerTodoAiIpcHandlers(bridge);
}

}  // namespace tools3000::core::bridge_detail

namespace tools3000::core {

void MessageBridge::broadcastAppearanceChanged(bool notifyWindowKit) {
    bridge_detail::broadcastAppearanceChangedEvent(notifyWindowKit);
}

}  // namespace tools3000::core
