#include "search/SearchFolderIndexBridge.h"
#include "search/SearchExclusionConfig.h"

#include "common/VolumeMountPolicy.h"
#include "common/search_protocol/SearchRequestLimits.h"
#include "core/Tools3000Version.h"
#include "core/config/ConfigManager.h"
#include "core/ipc/MessageBridge.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <array>
#include <cctype>
#include <filesystem>
#include <string_view>
#include <unordered_map>
#include <unordered_set>
#include <utility>

namespace tools3000::search {

namespace {

std::string expandUserEnvUtf8(const std::string& input, std::size_t maxUtf8Bytes) {
    if (input.find('%') == std::string::npos) {
        return input;
    }
    const std::wstring wideInput = tools3000::core::WinUtils::utf8ToWstring(input);
    if (wideInput.empty()) {
        return input;
    }
    constexpr DWORD kMaxExpandedChars = 4096;
    std::vector<wchar_t> buffer(kMaxExpandedChars, L'\0');
    const DWORD charsWritten = ExpandEnvironmentStringsW(wideInput.c_str(), buffer.data(), kMaxExpandedChars);
    if (charsWritten == 0 || charsWritten > kMaxExpandedChars) {
        return input;
    }
    const std::string expanded = tools3000::core::WinUtils::wstringToUtf8(
        std::wstring(buffer.data(), static_cast<std::size_t>(charsWritten - 1)));
    if (expanded.empty() || expanded.size() > maxUtf8Bytes) {
        return input;
    }
    return expanded;
}

nlohmann::json buildSystemDrivesAndMountsJson() {
    namespace vm = tools3000::common::volume_mount;
    auto drives = tools3000::core::WinUtils::getSystemDrives();
    nlohmann::json arr = nlohmann::json::array();
    for (const auto& d : drives) {
        const char up = vm::toUpperAsciiDrive(d.letter);
        const std::string letterStr = up ? std::string(1, up) : std::string(1, d.letter);
        arr.push_back({
            {"letter", letterStr},
            {"path", tools3000::core::WinUtils::wstringToUtf8(d.path)},
            {"volumeKey", letterStr},
            {"hostDriveLetter", letterStr},
            {"isMountPoint", false},
            {"isNetworkDrive", d.isNetworkDrive},
            {"remoteUnc", tools3000::core::WinUtils::wstringToUtf8(d.remoteUnc)},
            {"online", d.online},
            {"volumeLabel", tools3000::core::WinUtils::wstringToUtf8(d.volumeLabel)},
            {"fileSystem", tools3000::core::WinUtils::wstringToUtf8(d.fileSystem)},
            {"type", tools3000::core::WinUtils::wstringToUtf8(d.typeStr)},
            {"totalBytes", d.totalBytes},
            {"freeBytes", d.freeBytes}
        });
    }
    for (const auto& m : vm::enumerateMountPointFixedVolumes(/*populateStats=*/true)) {
        arr.push_back({
            {"letter", ""},
            {"path", vm::wideToUtf8(m.mountRoot)},
            {"displayPath", vm::wideToUtf8(vm::formatMountDisplayPath(m.mountRoot))},
            {"volumeKey", m.volumeKey},
            {"volumeGuid", vm::wideToUtf8(m.volumeGuid)},
            {"hostDriveLetter", m.hostDriveLetter ? std::string(1, m.hostDriveLetter) : std::string()},
            {"isMountPoint", true},
            {"isNetworkDrive", false},
            {"remoteUnc", ""},
            {"online", true},
            {"volumeLabel", vm::wideToUtf8(m.volumeLabel)},
            {"fileSystem", vm::wideToUtf8(m.fileSystem)},
            {"type", "Local Disk"},
            {"totalBytes", m.totalBytes},
            {"freeBytes", m.freeBytes}
        });
    }
    return arr;
}

nlohmann::json buildExternalCliInfoJson() {
    const std::filesystem::path exeDir = tools3000::core::WinUtils::getExeDirectory();
    const std::filesystem::path companion = exeDir / L"tools3000-cli.exe";
    std::error_code ec;
    bool installed = std::filesystem::exists(companion, ec);
    std::filesystem::path resolved = companion;
    if (!installed) {
        // 开发态回退探测 build/bin/Release 与 Cargo 产物路径
        const std::filesystem::path parent2 = exeDir.parent_path().parent_path();
        const std::filesystem::path devCargo =
            parent2 / L"src" / L"cli" / L"target" / L"x86_64-pc-windows-msvc" / L"release" / L"tools3000-cli.exe";
        if (std::filesystem::exists(devCargo, ec)) {
            resolved = devCargo;
            installed = true;
        }
    }
    return {
        {"installed", installed},
        {"executablePath", tools3000::core::WinUtils::wstringToUtf8(resolved.wstring())},
        {"version", tools3000::version::string()}
    };
}

}  // namespace

std::vector<IndexedFolderConfig> readIndexedFoldersFromConfig() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    const nlohmann::json raw = cfg.get<nlohmann::json>("/search/indexedFolders", nlohmann::json::array());
    return parseAndSanitizeIndexedFoldersJson(raw);
}

std::vector<std::string> readPortableAppDirsFromConfig() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    const auto raw = cfg.get<nlohmann::json>("/search/portableAppDirs", nlohmann::json::array());
    std::vector<std::string> out;
    if (raw.is_array()) {
        for (const auto& item : raw) {
            if (item.is_string()) {
                std::string dir = expandUserEnvUtf8(
                    item.get<std::string>(),
                    tools3000::service::search_limits::MaxPathUtf8Bytes);
                if (!dir.empty() && out.size() < 32) {
                    out.push_back(std::move(dir));
                }
            }
        }
    }
    return out;
}

std::vector<std::string> getCustomContentExtsFromConfig() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    if (cfg.has("/search/customContentFormats")) {
        return normalizeFormatListJson(
            cfg.get<nlohmann::json>("/search/customContentFormats", nlohmann::json::array()));
    }
    if (cfg.has("/search/contentExtensions")) {
        return normalizeFormatListJson(
            cfg.get<nlohmann::json>("/search/contentExtensions", nlohmann::json::array()));
    }
    const auto uiPrefs = cfg.get<nlohmann::json>("/search/uiPreferences", nlohmann::json::object());
    if (uiPrefs.is_object() && uiPrefs.contains("customContentFormats")) {
        return normalizeFormatListJson(uiPrefs["customContentFormats"]);
    }
    return {};
}

std::vector<std::string> getDisabledContentExtsFromConfig() {
    static const std::unordered_map<std::string, std::vector<std::string>> kContentCategoryExts = {
        {"doc", {"doc", "dot", "docx", "docm", "dotx", "xls", "xlt", "xlsx", "xlsm", "xltx", "ppt", "pot", "pptx", "pptm", "potx", "wps", "wpt", "et", "ett", "dps", "dpt", "odt", "ods", "odp", "eml", "msg", "chm", "one", "pdf", "txt", "md", "markdown", "rtf", "csv", "tsv", "log", "epub", "tex", "bib", "rst", "adoc"}},
        {"code", {"c", "cpp", "cc", "cxx", "h", "hpp", "hxx", "cs", "rs", "go", "zig", "nim", "java", "kt", "kts", "scala", "groovy", "dart", "swift", "m", "mm", "js", "jsx", "mjs", "cjs", "ts", "tsx", "vue", "svelte", "astro", "html", "htm", "css", "scss", "sass", "less", "proto", "graphql", "gql", "thrift", "prisma", "json", "jsonc", "json5", "xml", "xaml", "yaml", "yml", "toml", "ini", "cfg", "conf", "config", "properties", "env", "reg", "lock", "plist", "prefs", "py", "pyw", "rb", "php", "pl", "pm", "lua", "sh", "bash", "zsh", "ps1", "psm1", "psd1", "bat", "cmd", "vbs", "ahk", "au3", "sql", "prc", "fnc", "trg", "pks", "pkb", "pls", "ch", "pld", "asm", "s", "glsl", "hlsl", "vert", "frag", "geom", "comp", "shader", "wgsl"}},
        {"design", {"dxf", "psd", "ai"}},
        {"archive", {"zip", "rar", "7z", "tar", "gz", "bz2", "xz", "iso"}}
    };
    auto& cfg = tools3000::core::ConfigManager::instance();
    // 单一事实源读取优先级：顶层 /search/disabledContentFormats 优先；顶层缺失时回退 uiPreferences；
    // 仅当两者均缺失（未迁移历史配置）时才兼容旧版 contentCategory_* 开关。
    if (cfg.has("/search/disabledContentFormats")) {
        return normalizeFormatListJson(
            cfg.get<nlohmann::json>("/search/disabledContentFormats", nlohmann::json::array()));
    }
    const auto uiPrefs = cfg.get<nlohmann::json>("/search/uiPreferences", nlohmann::json::object());
    if (uiPrefs.is_object() && uiPrefs.contains("disabledContentFormats")) {
        return normalizeFormatListJson(uiPrefs["disabledContentFormats"]);
    }

    std::vector<std::string> disabled;
    for (const auto& [cat, exts] : kContentCategoryExts) {
        const std::string key = "/search/contentCategory_" + cat;
        const bool enabled = cfg.get<bool>(key, true);
        if (!enabled) {
            for (const auto& ext : exts) {
                if (std::find(disabled.begin(), disabled.end(), ext) == disabled.end()) {
                    disabled.push_back(ext);
                }
            }
        }
    }
    return disabled;
}

std::vector<std::pair<std::string, double>> getDialogPriorityPathsFromConfig() {
    std::vector<std::pair<std::string, double>> result;
    auto& cfg = tools3000::core::ConfigManager::instance();
    auto favs = cfg.get<std::vector<std::string>>("/dialog/favorites", {});
    for (const auto& path : favs) {
        if (!path.empty()) result.emplace_back(path, 4500.0);
    }
    auto recents = cfg.get<std::vector<std::string>>("/dialog/recentPaths", {});
    for (std::size_t idx = 0; idx < recents.size(); ++idx) {
        const auto& path = recents[idx];
        if (!path.empty()) {
            const double decayed = (std::max)(2600.0, 4800.0 - static_cast<double>(idx) * 180.0);
            result.emplace_back(path, decayed);
        }
    }
    auto appMem = cfg.get<nlohmann::json>("/dialog/appMemories", nlohmann::json::object());
    if (appMem.is_object()) {
        for (const auto& [_, item] : appMem.items()) {
            if (item.is_object()) {
                std::string p = item.value("path", "");
                if (!p.empty()) result.emplace_back(p, 5200.0);
                std::string fw = item.value("fixedWorkspace", "");
                if (!fw.empty()) result.emplace_back(fw, 5500.0);
            }
        }
    }
    return result;
}

nlohmann::json normalizeDriveLettersJson(const nlohmann::json& raw) {
    namespace vm = tools3000::common::volume_mount;
    std::array<bool, 26> seenLetters{};
    std::vector<std::string> mountKeys;
    std::unordered_set<std::string> seenMounts;
    auto addTok = [&](std::string_view tok) {
        const auto norm = vm::normalizeExcludeVolumeToken(tok);
        if (!norm.has_value() || norm->empty()) return;
        if (vm::isDriveLetterVolumeKey(*norm)) {
            seenLetters[static_cast<size_t>((*norm)[0] - 'A')] = true;
        } else if (seenMounts.insert(*norm).second) {
            mountKeys.push_back(*norm);
        }
    };
    if (raw.is_string()) {
        const std::string_view sv = raw.get_ref<const std::string&>();
        for (size_t pos = 0; pos < sv.size();) {
            const size_t sep = sv.find_first_of(",;\r\n", pos);
            const std::string_view seg = sep == std::string_view::npos ? sv.substr(pos) : sv.substr(pos, sep - pos);
            if (vm::normalizeExcludeVolumeToken(seg).has_value()) {
                addTok(seg);
            } else {
                for (size_t sp = 0; sp < seg.size();) {
                    const size_t ws = seg.find_first_of(" \t", sp);
                    addTok(ws == std::string_view::npos ? seg.substr(sp) : seg.substr(sp, ws - sp));
                    if (ws == std::string_view::npos) break;
                    sp = ws + 1;
                }
            }
            if (sep == std::string_view::npos) break;
            pos = sep + 1;
        }
    } else if (raw.is_array()) {
        for (const auto& item : raw) {
            if (item.is_string()) addTok(item.get_ref<const std::string&>());
        }
    }
    std::sort(mountKeys.begin(), mountKeys.end());
    nlohmann::json out = nlohmann::json::array();
    for (size_t i = 0; i < 26u; ++i) {
        if (seenLetters[i]) out.push_back(std::string(1, static_cast<char>('A' + i)));
    }
    for (auto& mk : mountKeys) out.push_back(std::move(mk));
    return out;
}

nlohmann::json readIndexExcludeDrivesFromConfig() {
    return normalizeDriveLettersJson(
        tools3000::core::ConfigManager::instance().get<nlohmann::json>(
            "/search/indexExcludeDrives", nlohmann::json::array()));
}

bool pushIndexExcludeDrivesToRunningService(bool onlyIfConfigured, const FolderIndexBridgeCallbacks& cb) {
    if (!cb.isServiceOnline || !cb.isServiceOnline() || !cb.queryOnlineService) {
        return false;
    }
    if (onlyIfConfigured && !tools3000::core::ConfigManager::instance().has("/search/indexExcludeDrives")) {
        return true;
    }
    nlohmann::json req = {
        {"action", "updateIndexExcludeDrives"},
        {"excludeDrives", readIndexExcludeDrivesFromConfig()}
    };
    auto resp = cb.queryOnlineService(req.dump(), 2500);
    return resp && !resp->empty();
}

void syncEnabledDrivesToRunningService(const std::string& updatedEnabledDrives,
                                       const FolderIndexBridgeCallbacks& cb) {
    if (!cb.queryOnlineService) return;
    nlohmann::json drivesArr = normalizeDriveLettersJson(updatedEnabledDrives);
    if (drivesArr.empty() && std::all_of(updatedEnabledDrives.begin(), updatedEnabledDrives.end(),
            [](unsigned char c) { return std::isspace(c) != 0; })) {
        std::unordered_set<char> seenDrives;
        for (const auto& d : tools3000::core::WinUtils::getSystemDrives()) {
            const unsigned char lch = static_cast<unsigned char>(d.letter);
            if (d.typeStr == L"fixed" && std::isalpha(lch) &&
                seenDrives.insert(static_cast<char>(std::toupper(lch))).second) {
                drivesArr.push_back(std::string(1, static_cast<char>(std::toupper(lch))));
            }
        }
    }
    if (!drivesArr.empty()) {
        (void)cb.queryOnlineService(
            nlohmann::json({{"action", "syncVolumes"}, {"drives", std::move(drivesArr)}}).dump(), 2500);
    }
}

void activateUserFolderWorkerIfServiceOnline(const FolderIndexBridgeCallbacks& cb) {
    if (cb.isShuttingDown && cb.isShuttingDown()) return;
    if (!cb.isServiceOnline || !cb.isServiceOnline() || !cb.queryOnlineService) return;

    auto& worker = UserFolderIndexWorker::instance();
    const auto configs = readIndexedFoldersFromConfig();
    bool anyEnabled = false;
    for (const auto& c : configs) {
        if (c.enabled) {
            anyEnabled = true;
            break;
        }
    }
    worker.setConfigs(configs, /*deleteSnapshotsForRemoved=*/false);
    if (!anyEnabled && !worker.isActive()) {
        return;
    }
    worker.activate([cb](const nlohmann::json& req, nlohmann::json& resp) -> bool {
        if (cb.isShuttingDown && cb.isShuttingDown()) return false;
        auto rawResp = cb.queryOnlineService(req.dump(), 15000);
        if (!rawResp || rawResp->empty()) return false;
        try {
            resp = nlohmann::json::parse(*rawResp);
            return true;
        } catch (...) {
            return false;
        }
    });
}

void applyIndexedFoldersConfigUpdate(const std::vector<IndexedFolderConfig>& updatedFolders,
                                     const FolderIndexBridgeCallbacks& cb) {
    auto& folderWorker = UserFolderIndexWorker::instance();
    folderWorker.setConfigs(updatedFolders, /*deleteSnapshotsForRemoved=*/true);
    // 仅当搜索服务当前已在线时热激活网络盘/自定义目录索引，绝不越权唤醒未运行服务
    if (cb.isServiceOnline && cb.isServiceOnline()) {
        activateUserFolderWorkerIfServiceOnline(cb);
    }
}

void registerSearchFolderIndexHandlers(tools3000::core::MessageBridge& bridge,
                                       FolderIndexBridgeCallbacks callbacks) {
    bridge.registerHandler("search.getDrives", [](const nlohmann::json&) -> nlohmann::json {
        return buildSystemDrivesAndMountsJson();
    });

    bridge.registerHandler("search.setIndexExcludeDrives", [callbacks](const nlohmann::json& params) -> nlohmann::json {
        const nlohmann::json raw = params.is_object()
            ? (params.contains("indexExcludeDrives") ? params["indexExcludeDrives"]
               : (params.contains("excludeDrives") ? params["excludeDrives"]
                  : (params.contains("drives") ? params["drives"] : nlohmann::json::array())))
            : nlohmann::json::array();
        const nlohmann::json clean = normalizeDriveLettersJson(raw);
        if (!tools3000::core::ConfigManager::instance().mergePatch(
                {{"search", {{"indexExcludeDrives", clean}}}}, "/search")) {
            return {{"success", false}, {"error", "failed to persist indexExcludeDrives"}};
        }
        const bool synced = pushIndexExcludeDrivesToRunningService(/*onlyIfConfigured=*/false, callbacks);
        tools3000::core::MessageBridge::instance().pushEvent(
            "search:settingsChanged", {{"indexExcludeDrives", clean}});
        return {{"success", true}, {"indexExcludeDrives", clean}, {"serviceSynced", synced}};
    });

    bridge.registerHandler("search.getIndexedFoldersStatus", [callbacks](const nlohmann::json&) -> nlohmann::json {
        // 严格只读，0 网络探测、0 服务唤醒
        auto& worker = UserFolderIndexWorker::instance();
        const bool serviceRunning = callbacks.isServiceOnline && callbacks.isServiceOnline();
        return {
            {"success", true},
            {"active", worker.isActive()},
            {"serviceRunning", serviceRunning},
            {"folders", worker.getStatusSnapshotJson()}
        };
    });

    bridge.registerHandler("search.syncIndexedFolder", [callbacks](const nlohmann::json& params) -> nlohmann::json {
        const std::string targetId = params.is_object()
            ? params.value("id", params.value("volumeKey", std::string{}))
            : std::string{};
        // 用户在设置页显式点击「立即同步」属于明确主动触发，允许按需启动搜索服务
        const bool running = callbacks.ensureServiceRunningForExplicitSync &&
                             callbacks.ensureServiceRunningForExplicitSync();
        if (!running) {
            return {
                {"success", false},
                {"serviceRunning", false},
                {"error", "search service unavailable"}
            };
        }
        activateUserFolderWorkerIfServiceOnline(callbacks);
        auto& worker = UserFolderIndexWorker::instance();
        const bool triggered = worker.triggerSyncNow(targetId);
        return {
            {"success", true},
            {"serviceRunning", true},
            {"triggered", triggered},
            {"folders", worker.getStatusSnapshotJson()}
        };
    });

    bridge.registerHandler("search.getExternalCliInfo", [](const nlohmann::json&) -> nlohmann::json {
        return buildExternalCliInfoJson();
    });
}

}  // namespace tools3000::search
