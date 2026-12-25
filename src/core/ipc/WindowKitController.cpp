// ─────────────────────────────────────────────────────────────────────────────
// WindowKitController.cpp — 纯 Rust 独立窗口管理引擎宿主控制器实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/ipc/WindowKitController.h"
#include "core/ipc/WindowKitLayoutSupport.h"

#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyConflictValidator.h"
#include "core/hotkey/SharedInputCoherence.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/ProcessShutdownCoordinator.h"
#include "core/utils/TraceId.h"
#include "core/utils/WinUtils.h"

#include <psapi.h>
#include <shellscalingapi.h>
#include <shlobj.h>
#include <shobjidl.h>

#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdio>
#include <cwctype>
#include <fstream>
#include <sstream>
#include <unordered_map>
#include <unordered_set>

namespace {

constexpr DWORD kGracefulShutdownTimeoutMs = 1500;
constexpr int kCrashWindowSeconds = 30;
constexpr size_t kMaxCrashesInWindow = 2;

void ensurePortableDataRootEnvironment() noexcept {
    try {
        const DWORD existingLen = GetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", nullptr, 0);
        if (existingLen > 1) {
            std::vector<wchar_t> existingBuf(existingLen, L'\0');
            const DWORD copied = GetEnvironmentVariableW(
                L"TOOLS3000_DATA_ROOT", existingBuf.data(), existingLen);
            if (copied > 0 && copied < existingLen) {
                const std::filesystem::path existingPath(std::wstring(existingBuf.data(), copied));
                if (existingPath.is_absolute()) {
                    return;
                }
            }
        }
        if (!tools3000::core::WinUtils::isPortableMode()) {
            return;
        }
        const auto dataDir = tools3000::core::WinUtils::getAppDataDirectory();
        if (!dataDir.empty() && dataDir.is_absolute()) {
            (void)SetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", dataDir.c_str());
        }
    } catch (...) {
    }
}

std::filesystem::path makeUniqueOneShotTempPath(const wchar_t* prefix) {
    static std::atomic<uint64_t> s_seq{0};
    const uint64_t seq = s_seq.fetch_add(1, std::memory_order_relaxed);
    return tools3000::core::WinUtils::getConfigDirectory() /
        (std::wstring(prefix) +
         std::to_wstring(GetTickCount64()) + L"_" +
         std::to_wstring(GetCurrentThreadId()) + L"_" +
         std::to_wstring(seq) + L".json");
}

std::string toUpperAsciiCopyLocal(std::string s) {
    for (char& ch : s) {
        if (ch >= 'a' && ch <= 'z') {
            ch = static_cast<char>(ch - 'a' + 'A');
        }
    }
    return s;
}

bool isHardwareMonitorId(const std::string& lowerId) {
    return lowerId.rfind("display#", 0) == 0 || lowerId.rfind("edid_", 0) == 0;
}

// 进程内零子进程、零临时文件 CCD 硬件显示器枚举（与 WindowKit Rust enumerate_monitors 100% 同源同构）
nlohmann::json enumerateMonitorsInProcess() {
    std::unordered_map<std::string, std::pair<std::string, std::string>> ccdMap;

    UINT32 pathCount = 0;
    UINT32 modeCount = 0;
    if (GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &pathCount, &modeCount) == ERROR_SUCCESS &&
        pathCount > 0) {
        std::vector<DISPLAYCONFIG_PATH_INFO> paths(pathCount);
        std::vector<DISPLAYCONFIG_MODE_INFO> modes(modeCount);
        if (QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &pathCount,
                paths.data(),
                &modeCount,
                modes.data(),
                nullptr) == ERROR_SUCCESS) {
            for (UINT32 i = 0; i < pathCount; ++i) {
                DISPLAYCONFIG_SOURCE_DEVICE_NAME srcName{};
                srcName.header.type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
                srcName.header.size = sizeof(srcName);
                srcName.header.adapterId = paths[i].sourceInfo.adapterId;
                srcName.header.id = paths[i].sourceInfo.id;
                if (DisplayConfigGetDeviceInfo(&srcName.header) != ERROR_SUCCESS) {
                    continue;
                }
                const std::string gdiName = tools3000::core::WinUtils::wstringToUtf8(srcName.viewGdiDeviceName);
                if (gdiName.empty()) {
                    continue;
                }

                DISPLAYCONFIG_TARGET_DEVICE_NAME targetName{};
                targetName.header.type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
                targetName.header.size = sizeof(targetName);
                targetName.header.adapterId = paths[i].targetInfo.adapterId;
                targetName.header.id = paths[i].targetInfo.id;
                if (DisplayConfigGetDeviceInfo(&targetName.header) != ERROR_SUCCESS) {
                    continue;
                }

                const std::string friendly =
                    tools3000::core::WinUtils::wstringToUtf8(targetName.monitorFriendlyDeviceName);
                std::string devPath =
                    tools3000::core::WinUtils::wstringToUtf8(targetName.monitorDevicePath);

                std::string stableId;
                if (!devPath.empty()) {
                    if (devPath.rfind("\\\\?\\", 0) == 0) {
                        devPath.erase(0, 4);
                    }
                    stableId = toUpperAsciiCopyLocal(devPath);
                } else if (targetName.edidManufactureId != 0 || targetName.edidProductCodeId != 0) {
                    char buf[64]{};
                    std::snprintf(
                        buf,
                        sizeof(buf),
                        "EDID_%04X_%04X_%u",
                        static_cast<unsigned>(targetName.edidManufactureId),
                        static_cast<unsigned>(targetName.edidProductCodeId),
                        static_cast<unsigned>(paths[i].targetInfo.id));
                    stableId = buf;
                } else {
                    stableId = gdiName;
                }
                const std::string label = friendly.empty() ? gdiName : friendly;
                ccdMap[toUpperAsciiCopyLocal(gdiName)] = {stableId, label};
            }
        }
    }

    struct RawMon {
        std::string id;
        std::string deviceName;
        std::string name;
        RECT rcMonitor{};
        RECT rcWork{};
        UINT dpi = 96;
        bool isPrimary = false;
    };
    struct EnumCtx {
        const std::unordered_map<std::string, std::pair<std::string, std::string>>* ccdMap = nullptr;
        std::vector<RawMon> items;
    };
    EnumCtx ctx{&ccdMap, {}};

    EnumDisplayMonitors(
        nullptr,
        nullptr,
        [](HMONITOR hMon, HDC, LPRECT, LPARAM lp) -> BOOL {
            auto* c = reinterpret_cast<EnumCtx*>(lp);
            MONITORINFOEXW mi{};
            mi.cbSize = sizeof(mi);
            if (!GetMonitorInfoW(hMon, &mi)) {
                return TRUE;
            }
            const std::string devName = tools3000::core::WinUtils::wstringToUtf8(mi.szDevice);
            const std::string upperDev = toUpperAsciiCopyLocal(devName);
            std::string stableId = devName;
            std::string label = devName;
            if (auto it = c->ccdMap->find(upperDev); it != c->ccdMap->end()) {
                stableId = it->second.first;
                label = it->second.second;
            }
            UINT dpiX = 96;
            UINT dpiY = 96;
            if (FAILED(GetDpiForMonitor(hMon, MDT_EFFECTIVE_DPI, &dpiX, &dpiY)) || dpiX == 0) {
                dpiX = 96;
            }
            RawMon item;
            item.id = std::move(stableId);
            item.deviceName = devName;
            item.name = std::move(label);
            item.rcMonitor = mi.rcMonitor;
            item.rcWork = mi.rcWork;
            item.dpi = dpiX;
            item.isPrimary = (mi.dwFlags & MONITORINFOF_PRIMARY) != 0;
            c->items.push_back(std::move(item));
            return TRUE;
        },
        reinterpret_cast<LPARAM>(&ctx));

    std::sort(ctx.items.begin(), ctx.items.end(), [](const RawMon& a, const RawMon& b) {
        if (a.isPrimary != b.isPrimary) return a.isPrimary > b.isPrimary;
        if (a.rcMonitor.left != b.rcMonitor.left) return a.rcMonitor.left < b.rcMonitor.left;
        return a.rcMonitor.top < b.rcMonitor.top;
    });

    nlohmann::json normalized = nlohmann::json::array();
    int idx = 1;
    for (const auto& m : ctx.items) {
        std::string displayName = m.name;
        if (displayName.empty() || displayName.rfind("\\\\.\\", 0) == 0) {
            displayName = "Display " + std::to_string(idx);
        }
        const int w = std::max(0, static_cast<int>(m.rcMonitor.right - m.rcMonitor.left));
        const int h = std::max(0, static_cast<int>(m.rcMonitor.bottom - m.rcMonitor.top));
        const int ww = std::max(0, static_cast<int>(m.rcWork.right - m.rcWork.left));
        const int wh = std::max(0, static_cast<int>(m.rcWork.bottom - m.rcWork.top));
        normalized.push_back({
            {"id", m.id},
            {"deviceName", m.deviceName},
            {"name", displayName},
            {"width", w},
            {"height", h},
            {"dpi", static_cast<int>(m.dpi)},
            {"isPrimary", m.isPrimary},
            {"rect", {{"x", m.rcMonitor.left}, {"y", m.rcMonitor.top}, {"w", w}, {"h", h}}},
            {"workArea", {{"x", m.rcWork.left}, {"y", m.rcWork.top}, {"w", ww}, {"h", wh}}}
        });
        ++idx;
    }
    return normalized;
}

const char* const kWindowKitHotkeyNames[] = {
    "WindowKit: Toggle Always on Top",
    "WindowKit: Move Next Zone",
    "WindowKit: Move Prev Zone",
    "WindowKit: Restore From Zone",
    "WindowKit: Move Next Monitor",
    "WindowKit: Rescue Offscreen",
    "WindowKit: Minimize To Tray",
    "WindowKit: Restore All Tray",
    "WindowKit: Opacity Up",
    "WindowKit: Opacity Down",
    "WindowKit: Opacity Reset",
    "WindowKit: Open Layout Editor",
    "WindowKit: Open Quick Switch",
    "WindowKit: Open Workspace Hub",
};

const char* mapWindowKitConfigKeyToRegName(const std::string& configKey) noexcept {
    if (configKey == "toggleAlwaysOnTop") return kWindowKitHotkeyNames[0];
    if (configKey == "moveNextZone") return kWindowKitHotkeyNames[1];
    if (configKey == "movePrevZone") return kWindowKitHotkeyNames[2];
    if (configKey == "restoreFromZone") return kWindowKitHotkeyNames[3];
    if (configKey == "moveNextMonitor") return kWindowKitHotkeyNames[4];
    if (configKey == "rescueOffscreen") return kWindowKitHotkeyNames[5];
    if (configKey == "minimizeToTray") return kWindowKitHotkeyNames[6];
    if (configKey == "restoreAllTray") return kWindowKitHotkeyNames[7];
    if (configKey == "opacityUp") return kWindowKitHotkeyNames[8];
    if (configKey == "opacityDown") return kWindowKitHotkeyNames[9];
    if (configKey == "opacityReset") return kWindowKitHotkeyNames[10];
    if (configKey == "openLayoutEditor") return kWindowKitHotkeyNames[11];
    if (configKey == "openQuickSwitch") return kWindowKitHotkeyNames[12];
    if (configKey == "openWorkspaceHub") return kWindowKitHotkeyNames[13];
    return nullptr;
}

const char* mapWindowKitHotkeyRegNameToConfigKey(const std::string& regName) noexcept {
    if (regName == kWindowKitHotkeyNames[0]) return "toggleAlwaysOnTop";
    if (regName == kWindowKitHotkeyNames[1]) return "moveNextZone";
    if (regName == kWindowKitHotkeyNames[2]) return "movePrevZone";
    if (regName == kWindowKitHotkeyNames[3]) return "restoreFromZone";
    if (regName == kWindowKitHotkeyNames[4]) return "moveNextMonitor";
    if (regName == kWindowKitHotkeyNames[5]) return "rescueOffscreen";
    if (regName == kWindowKitHotkeyNames[6]) return "minimizeToTray";
    if (regName == kWindowKitHotkeyNames[7]) return "restoreAllTray";
    if (regName == kWindowKitHotkeyNames[8]) return "opacityUp";
    if (regName == kWindowKitHotkeyNames[9]) return "opacityDown";
    if (regName == kWindowKitHotkeyNames[10]) return "opacityReset";
    if (regName == kWindowKitHotkeyNames[11]) return "openLayoutEditor";
    if (regName == kWindowKitHotkeyNames[12]) return "openQuickSwitch";
    if (regName == kWindowKitHotkeyNames[13]) return "openWorkspaceHub";
    return nullptr;
}

bool isLikelyFileDialogFallback(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return false;
    wchar_t cls[64]{};
    if (GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls))) <= 0 ||
        wcscmp(cls, L"#32770") != 0) {
        return false;
    }
    bool hasShellView = false;
    EnumChildWindows(
        hwnd,
        [](HWND child, LPARAM lp) -> BOOL {
            wchar_t childCls[64]{};
            if (GetClassNameW(child, childCls, static_cast<int>(std::size(childCls))) > 0) {
                if (wcscmp(childCls, L"SHELLDLL_DefView") == 0 ||
                    wcscmp(childCls, L"DirectUIHWND") == 0) {
                    *reinterpret_cast<bool*>(lp) = true;
                    return FALSE;
                }
            }
            return TRUE;
        },
        reinterpret_cast<LPARAM>(&hasShellView));
    return hasShellView;
}

std::string toLowerAsciiCopy(std::string s) {
    std::transform(s.begin(), s.end(), s.begin(), [](unsigned char c) {
        return static_cast<char>(std::tolower(c));
    });
    return s;
}

std::string sanitizeShortcutFileName(const std::string& rawName) {
    std::string cleaned;
    cleaned.reserve(rawName.size());
    for (unsigned char c : rawName) {
        if (c < 0x20 || c == '<' || c == '>' || c == ':' || c == '"' ||
            c == '/' || c == '\\' || c == '|' || c == '?' || c == '*') {
            cleaned.push_back('_');
        } else {
            cleaned.push_back(static_cast<char>(c));
        }
    }
    while (!cleaned.empty() && (cleaned.front() == ' ' || cleaned.front() == '.')) {
        cleaned.erase(cleaned.begin());
    }
    while (!cleaned.empty() && (cleaned.back() == ' ' || cleaned.back() == '.')) {
        cleaned.pop_back();
    }
    if (cleaned.empty()) {
        cleaned = "Tools3000 Workspace";
    }
    if (cleaned.size() > 80) {
        cleaned.resize(80);
    }
    return cleaned;
}

nlohmann::json normalizeRectToXywh(const nlohmann::json& r) {
    if (!r.is_object()) {
        return {{"x", 0}, {"y", 0}, {"w", 0}, {"h", 0}};
    }
    const int left = r.value("left", r.value("x", 0));
    const int top = r.value("top", r.value("y", 0));
    const int width = r.contains("w")
        ? r.value("w", 0)
        : (r.contains("width") ? r.value("width", 0) : (r.value("right", left) - left));
    const int height = r.contains("h")
        ? r.value("h", 0)
        : (r.contains("height") ? r.value("height", 0) : (r.value("bottom", top) - top));
    return {
        {"x", left},
        {"y", top},
        {"w", std::max(0, width)},
        {"h", std::max(0, height)}
    };
}

nlohmann::json normalizeWorkspaceAppForUi(const nlohmann::json& w, size_t seq) {
    nlohmann::json entry = {
        {"id", w.value("id", "app_" + std::to_string(seq + 1))},
        {"entryKind", w.value("entryKind", std::string("app"))},
        {"projectPath", w.value("projectPath", std::string{})},
        {"appName", w.value("appName", w.value("processName", std::string{}))},
        {"exePath", w.value("exePath", std::string{})},
        {"processName", w.value("processName", std::string{})},
        {"args", w.value("args", std::string{})},
        {"titleHint", w.value("titleHint", w.value("title", std::string{}))},
        {"aumid", w.value("aumid", std::string{})},
        {"iconDataUrl", w.value("iconDataUrl", std::string{})},
        {"monitorId", w.value("monitorId", std::string{})},
        {"monitorFriendly", w.value("monitorFriendly", std::string{})},
        {"monitorOrientation", w.value("monitorOrientation", std::string("landscape"))},
        {"monitorIndex", w.value("monitorIndex", 0)},
        {"maximized", w.value("maximized", false)},
        {"minimized", w.value("minimized", false)},
        {"runAsAdmin", w.value("runAsAdmin", false)},
        {"alwaysOnTop", w.value("alwaysOnTop", false)},
        {"opacityPercent", w.value("opacityPercent", 100)}
    };
    if (w.contains("rect") && w["rect"].is_object()) {
        entry["rect"] = normalizeRectToXywh(w["rect"]);
    }
    if (w.contains("relRect") && w["relRect"].is_object()) {
        entry["relRect"] = w["relRect"];
    }
    if (w.contains("zoneIndex") && w["zoneIndex"].is_number_integer()) {
        entry["zoneIndex"] = w["zoneIndex"];
    }
    if (w.contains("zoneIndices") && w["zoneIndices"].is_array()) {
        entry["zoneIndices"] = w["zoneIndices"];
    }
    return entry;
}

std::string formatGuidBytesLower(const uint8_t* b) {
    if (!b) return {};
    const uint32_t d1 = static_cast<uint32_t>(b[0]) | (static_cast<uint32_t>(b[1]) << 8) |
                        (static_cast<uint32_t>(b[2]) << 16) | (static_cast<uint32_t>(b[3]) << 24);
    const uint16_t d2 = static_cast<uint16_t>(b[4]) | (static_cast<uint16_t>(b[5]) << 8);
    const uint16_t d3 = static_cast<uint16_t>(b[6]) | (static_cast<uint16_t>(b[7]) << 8);
    if (d1 == 0 && d2 == 0 && d3 == 0 && b[8] == 0 && b[9] == 0 && b[10] == 0 && b[11] == 0 &&
        b[12] == 0 && b[13] == 0 && b[14] == 0 && b[15] == 0) {
        return {};
    }
    char buf[40]{};
    std::snprintf(
        buf,
        sizeof(buf),
        "%08x-%04x-%04x-%02x%02x-%02x%02x%02x%02x%02x%02x",
        d1, d2, d3,
        b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]);
    return std::string(buf);
}

std::string queryVirtualDesktopCustomName(const std::string& guidLower) {
    if (guidLower.empty()) return {};
    const std::wstring keyPath =
        L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops\\Desktops\\{" +
        tools3000::core::WinUtils::utf8ToWstring(guidLower) + L"}";
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, keyPath.c_str(), 0, KEY_READ, &hKey) != ERROR_SUCCESS) {
        return {};
    }
    DWORD type = 0;
    wchar_t buf[256]{};
    DWORD cbData = sizeof(buf);
    const LONG rc = RegQueryValueExW(
        hKey, L"Name", nullptr, &type, reinterpret_cast<LPBYTE>(buf), &cbData);
    RegCloseKey(hKey);
    if (rc != ERROR_SUCCESS || type != REG_SZ || cbData < sizeof(wchar_t)) {
        return {};
    }
    buf[255] = L'\0';
    return tools3000::core::WinUtils::wstringToUtf8(buf);
}

std::string resolveEffectiveUiLangShort() {
    // 自定义扩展语种 ("custom:<id>") 自动收敛为其 baseLocale 对应的 16 官方白名单标签，
    // 保障纯 Rust WindowKit 引擎始终接收合法官方语言标识、零崩溃安全工作。
    const auto effective = tools3000::core::UiI18n::getEffectiveLanguage();
    return tools3000::core::UiI18n::toCanonicalTag(effective);
}

bool hasReparsePoint(const std::filesystem::path& p) noexcept {
    if (p.empty()) return false;
    const DWORD attrs = GetFileAttributesW(p.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
}

bool isHostSignedForElevatedGate() noexcept {
    static const bool s_hostSigned = []() {
        const auto exePath = tools3000::core::WinUtils::getExePath();
        return !exePath.empty() && tools3000::core::WinUtils::hasValidAuthenticodeSignature(exePath);
    }();
    return s_hostSigned;
}

std::string readFileUtf8(const std::filesystem::path& p) {
    std::ifstream ifs(p, std::ios::binary);
    if (!ifs.is_open()) return {};
    std::ostringstream oss;
    oss << ifs.rdbuf();
    return oss.str();
}

void deepMergeJson(nlohmann::json& target, const nlohmann::json& patch) {
    if (!target.is_object() || !patch.is_object()) {
        target = patch;
        return;
    }
    for (const auto& [k, v] : patch.items()) {
        if (v.is_object() && target.contains(k) && target[k].is_object() &&
            k != "monitorBindings") {
            deepMergeJson(target[k], v);
        } else {
            target[k] = v;
        }
    }
}

/// 将前端 SnapZoneLayout 转换为 Rust config.rs Schema v3 精确识别的布局 JSON（无缝兼容 None/Focus/Grid/Canvas）
nlohmann::json translateLayoutToRust(const nlohmann::json& uiLayout) {
    if (!uiLayout.is_object()) return nlohmann::json::object();
    nlohmann::json out = nlohmann::json::object();
    out["id"] = uiLayout.value("id", std::string("custom-layout"));
    out["name"] = uiLayout.value("name", out["id"].get<std::string>());
    const std::string kind = uiLayout.value("type", std::string("grid"));
    out["type"] = kind;
    out["builtIn"] = uiLayout.value("builtin", uiLayout.value("builtIn", false));
    out["wheelSwitchEnabled"] = uiLayout.value("wheelSwitchEnabled", true);
    if (uiLayout.contains("templateKind") && uiLayout["templateKind"].is_string() &&
        !uiLayout["templateKind"].get<std::string>().empty()) {
        out["templateKind"] = uiLayout["templateKind"];
    }
    if (uiLayout.contains("zoneCount") && uiLayout["zoneCount"].is_number_integer()) {
        out["zoneCount"] = uiLayout["zoneCount"];
    }
    if (uiLayout.contains("showSpacing") && uiLayout["showSpacing"].is_boolean()) {
        out["showSpacing"] = uiLayout["showSpacing"];
    }
    if (uiLayout.contains("gap") && uiLayout["gap"].is_number_integer()) {
        out["gap"] = uiLayout["gap"];
    }
    if (uiLayout.contains("highlightDistance") && uiLayout["highlightDistance"].is_number_integer()) {
        out["highlightDistance"] = uiLayout["highlightDistance"];
    }
    if (uiLayout.contains("hotkeyDigit") && uiLayout["hotkeyDigit"].is_number_integer()) {
        const int d = uiLayout["hotkeyDigit"].get<int>();
        if (d >= 0 && d <= 9) {
            out["hotkeyDigit"] = d;
        }
    }
    if (uiLayout.contains("defaultHorizontal") && uiLayout["defaultHorizontal"].is_boolean()) {
        out["defaultHorizontal"] = uiLayout["defaultHorizontal"];
    }
    if (uiLayout.contains("defaultVertical") && uiLayout["defaultVertical"].is_boolean()) {
        out["defaultVertical"] = uiLayout["defaultVertical"];
    }

    if (kind == "none" || kind == "focus") {
        return out;
    }

    if (kind == "canvas") {
        nlohmann::json zones = nlohmann::json::array();
        if (uiLayout.contains("zones") && uiLayout["zones"].is_array()) {
            size_t seq = 0;
            for (const auto& z : uiLayout["zones"]) {
                if (!z.is_object()) continue;
                double x = z.value("x", 0.0);
                double y = z.value("y", 0.0);
                double w = z.value("w", z.value("width", 0.5));
                double h = z.value("h", z.value("height", 1.0));
                if (w > 1.0 || h > 1.0 || x > 1.0 || y > 1.0) {
                    x /= 100.0;
                    y /= 100.0;
                    w /= 100.0;
                    h /= 100.0;
                }
                zones.push_back({
                    {"index", z.value("id", z.value("index", static_cast<int>(seq)))},
                    {"x", std::clamp(x, 0.0, 0.99)},
                    {"y", std::clamp(y, 0.0, 0.99)},
                    {"width", std::clamp(w, 0.01, 1.0)},
                    {"height", std::clamp(h, 0.01, 1.0)}
                });
                ++seq;
            }
        }
        out["zones"] = std::move(zones);
    } else {
        out["rows"] = uiLayout.value("rows", 1);
        out["columns"] = uiLayout.value("columns", 2);
        if (uiLayout.contains("rowPercents")) out["rowWeights"] = uiLayout["rowPercents"];
        else if (uiLayout.contains("rowWeights")) out["rowWeights"] = uiLayout["rowWeights"];
        if (uiLayout.contains("colPercents")) out["colWeights"] = uiLayout["colPercents"];
        else if (uiLayout.contains("colWeights")) out["colWeights"] = uiLayout["colWeights"];
        if (uiLayout.contains("cellMap")) out["cellChildMap"] = uiLayout["cellMap"];
        else if (uiLayout.contains("cellChildMap")) out["cellChildMap"] = uiLayout["cellChildMap"];
    }
    return out;
}

/// 将 Rust 输出的 Schema v3 布局转换为前端精确识别的 SnapZoneLayout
nlohmann::json translateRustLayoutToUi(const nlohmann::json& rustLayout) {
    if (!rustLayout.is_object()) return nlohmann::json::object();
    const std::string kind = rustLayout.value("type", std::string("grid"));
    nlohmann::json out = {
        {"id", rustLayout.value("id", std::string("imported"))},
        {"name", rustLayout.value("name", std::string("Imported Layout"))},
        {"type", kind},
        {"builtin", rustLayout.value("builtIn", rustLayout.value("builtin", false))},
        {"wheelSwitchEnabled", rustLayout.value("wheelSwitchEnabled", true)}
    };
    if (rustLayout.contains("templateKind") && rustLayout["templateKind"].is_string()) {
        out["templateKind"] = rustLayout["templateKind"];
    }
    if (rustLayout.contains("zoneCount") && rustLayout["zoneCount"].is_number_integer()) {
        out["zoneCount"] = rustLayout["zoneCount"];
    }
    if (rustLayout.contains("showSpacing") && rustLayout["showSpacing"].is_boolean()) {
        out["showSpacing"] = rustLayout["showSpacing"];
    }
    if (rustLayout.contains("gap") && rustLayout["gap"].is_number_integer()) {
        out["gap"] = rustLayout["gap"];
    }
    if (rustLayout.contains("highlightDistance") && rustLayout["highlightDistance"].is_number_integer()) {
        out["highlightDistance"] = rustLayout["highlightDistance"];
    }
    if (rustLayout.contains("hotkeyDigit") && rustLayout["hotkeyDigit"].is_number_integer()) {
        const int d = rustLayout["hotkeyDigit"].get<int>();
        if (d >= 0 && d <= 9) {
            out["hotkeyDigit"] = d;
        }
    }
    if (rustLayout.contains("defaultHorizontal") && rustLayout["defaultHorizontal"].is_boolean()) {
        out["defaultHorizontal"] = rustLayout["defaultHorizontal"];
    }
    if (rustLayout.contains("defaultVertical") && rustLayout["defaultVertical"].is_boolean()) {
        out["defaultVertical"] = rustLayout["defaultVertical"];
    }

    if (kind == "none" || kind == "focus") {
        return out;
    }

    if (kind == "canvas") {
        nlohmann::json zones = nlohmann::json::array();
        if (rustLayout.contains("zones") && rustLayout["zones"].is_array()) {
            int seq = 0;
            for (const auto& z : rustLayout["zones"]) {
                if (!z.is_object()) continue;
                double x = z.value("x", 0.0);
                double y = z.value("y", 0.0);
                double w = z.value("width", z.value("w", 0.5));
                double h = z.value("height", z.value("h", 1.0));
                if (w <= 1.0 && h <= 1.0) {
                    x *= 100.0;
                    y *= 100.0;
                    w *= 100.0;
                    h *= 100.0;
                }
                zones.push_back({
                    {"id", z.value("index", seq)},
                    {"x", x},
                    {"y", y},
                    {"w", w},
                    {"h", h}
                });
                ++seq;
            }
        }
        out["zones"] = std::move(zones);
    } else {
        out["rows"] = rustLayout.value("rows", 1);
        out["columns"] = rustLayout.value("columns", 2);
        auto normalizeTo100 = [](const nlohmann::json& arr, int count) -> nlohmann::json {
            nlohmann::json res = nlohmann::json::array();
            if (arr.is_array() && !arr.empty()) {
                double sum = 0.0;
                for (const auto& v : arr) {
                    if (v.is_number() && v.get<double>() > 0.0) sum += v.get<double>();
                }
                if (sum > 0.0) {
                    for (const auto& v : arr) {
                        const double n = v.is_number() ? std::max(1.0, v.get<double>()) : 1.0;
                        res.push_back(std::round((n / sum) * 1000.0) / 10.0);
                    }
                    return res;
                }
            }
            const int n = std::max(1, count);
            for (int i = 0; i < n; ++i) res.push_back(std::round((1000.0 / n)) / 10.0);
            return res;
        };
        out["rowPercents"] = normalizeTo100(rustLayout.value("rowWeights", nlohmann::json::array()), out["rows"].get<int>());
        out["colPercents"] = normalizeTo100(rustLayout.value("colWeights", nlohmann::json::array()), out["columns"].get<int>());
        if (rustLayout.contains("cellChildMap")) {
            out["cellMap"] = rustLayout["cellChildMap"];
        }
    }
    return out;
}

std::string resolveAccentHex(const std::string& accentName) {
    if (accentName.size() == 7 && accentName[0] == '#') return accentName;
    if (accentName == "violet") return "#8B5CF6";
    if (accentName == "cyan") return "#06B6D4";
    if (accentName == "amber") return "#F59E0B";
    if (accentName == "mint") return "#10B981";
    if (accentName == "coral") return "#F43F5E";
    return "#3B82F6";
}

}  // namespace

namespace tools3000::core {

using wk_detail::buildBuiltinZoneLayouts;
using wk_detail::mapLegacyBuiltinLayoutId;

WindowKitController& WindowKitController::instance() {
    static WindowKitController inst;
    return inst;
}

WindowKitController::~WindowKitController() { shutdownInternal(/*unregisterHotkeys=*/false); }

bool WindowKitController::isRunningDesired() const noexcept {
    return m_shouldRun.load(std::memory_order_acquire);
}

nlohmann::json WindowKitController::buildDefaultSettingsJson() {
    return {
        {"features", {
            {"snapZones", false},
            {"workspaces", false},
            {"quickSwitch", false},
            {"alwaysOnTop", false},
            {"opacity", false},
            {"altDrag", false},
            {"focusBorder", false},
            {"multiMonitor", false}
        }},
        {"snapZones", {
            {"triggerMode", "shift"},
            {"edgeThresholdPx", 20},
            {"spanMultipleZones", true},
            {"showZoneNumbers", true},
            {"zoneGap", 16},
            {"overlayOpacity", 70},
            {"rememberLastZone", true},
            {"restoreOriginalSize", true},
            {"perVirtualDesktop", false},
            {"showOnAllMonitors", false},
            {"scrollWheelSwitchLayout", true},
            {"overrideWinArrows", false},
            {"moveByPosition", false},
            {"activeLayoutId", "template_priority_grid"},
            {"excludedApps", nlohmann::json::array()},
            {"layouts", buildBuiltinZoneLayouts()},
            {"monitorBindings", nlohmann::json::object()}
        }},
        {"workspaces", {
            {"minimizeUnrelated", false},
            {"unrelatedAction", "keep"},
            {"items", nlohmann::json::array()}
        }},
        {"quickSwitch", {
            {"replaceAltTab", true},
            {"sameAppEnabled", false},
            {"sameAppHotkey", "Alt+`"},
            {"currentMonitorOnly", false},
            {"currentDesktopOnly", true},
            {"showPreview", true},
            {"previewInDesktopPosition", false},
            {"showNumbers", true},
            {"showAppNames", false},
            {"largeIcons", true},
            {"visibleBorders", true},
            {"density", "comfortable"},
            {"enablePinyinSearch", true},
            {"rememberBounds", true},
            {"listWidthRatio", 0.34},
            {"customMonitorId", ""}
        }},
        {"alwaysOnTop", {
            {"showBorder", true},
            {"borderThickness", 2},
            {"borderColor", "#0ea5e9"}
        }},
        {"opacity", {
            {"stepPercent", 10},
            {"minPercent", 25},
            {"wheelOnTitlebar", true}
        }},
        {"altDrag", {
            {"modifier", "alt"},
            {"snapToZones", true},
            {"snapToEdges", true},
            {"excludedApps", nlohmann::json::array({
                "blender.exe", "photoshop.exe", "acad.exe", "revit.exe", "maya.exe",
                "3dsmax.exe", "houdini.exe", "mstsc.exe", "vmware.exe", "cs2.exe", "dota2.exe"
            })}
        }},
        {"focusBorder", {
            {"thickness", 2},
            {"color", "#8b5cf6"},
            {"cornerRadius", 10}
        }},
        {"multiMonitor", {
            {"centerNewWindows", false},
            {"enableTrayMinimize", true}
        }},
        {"hotkeys", {
            {"toggleAlwaysOnTop", "Ctrl+Win+T"},
            {"moveNextZone", "Win+Alt+Right"},
            {"movePrevZone", "Win+Alt+Left"},
            {"restoreFromZone", "Win+Alt+Down"},
            {"moveNextMonitor", "Ctrl+Alt+Win+Right"},
            {"rescueOffscreen", "Ctrl+Win+G"},
            {"minimizeToTray", "Ctrl+Win+Down"},
            {"restoreAllTray", "Ctrl+Win+Shift+Down"},
            {"opacityUp", "Ctrl+Win+Up"},
            {"opacityDown", "Ctrl+Win+PageDown"},
            {"opacityReset", "Ctrl+Win+0"},
            {"openLayoutEditor", "Win+Shift+~"},
            {"openQuickSwitch", ""},
            {"openWorkspaceHub", "Win+Ctrl+~"}
        }}
    };
}

bool WindowKitController::hasAnyActiveFeature(bool masterEnabled, const nlohmann::json& settings) noexcept {
    try {
        if (!masterEnabled || !settings.is_object()) {
            return false;
        }
        const auto it = settings.find("features");
        if (it == settings.end() || !it->is_object()) {
            return false;
        }
        for (const auto& [_, val] : it->items()) {
            if (val.is_boolean() && val.get<bool>()) {
                return true;
            }
        }
    } catch (...) {
    }
    return false;
}

WPARAM WindowKitController::resolveActionCode(const std::string& actionName) noexcept {
    if (actionName == "toggle_always_on_top" || actionName == "toggleAlwaysOnTop") return kWindowKitActionToggleAlwaysOnTop;
    if (actionName == "opacity_up" || actionName == "opacityUp") return kWindowKitActionOpacityUp;
    if (actionName == "opacity_down" || actionName == "opacityDown") return kWindowKitActionOpacityDown;
    if (actionName == "opacity_reset" || actionName == "opacityReset") return kWindowKitActionOpacityReset;
    if (actionName == "move_next_zone" || actionName == "moveNextZone") return kWindowKitActionMoveNextZone;
    if (actionName == "move_prev_zone" || actionName == "movePrevZone") return kWindowKitActionMovePrevZone;
    if (actionName == "move_zone_index" || actionName == "snapForegroundToZone") return kWindowKitActionMoveZoneIndex;
    if (actionName == "restore_from_zone" || actionName == "restoreFromZone") return kWindowKitActionRestoreFromZone;
    if (actionName == "rescue_offscreen" || actionName == "gatherOffscreen") return kWindowKitActionRescueOffscreen;
    if (actionName == "move_next_monitor" || actionName == "moveNextMonitor") return kWindowKitActionMoveNextMonitor;
    if (actionName == "minimize_to_tray" || actionName == "minimizeToTray") return kWindowKitActionMinimizeToTray;
    if (actionName == "restore_all_tray" || actionName == "restoreAllTray") return kWindowKitActionRestoreAllTray;
    if (actionName == "open_quick_switch" || actionName == "showQuickSwitch" || actionName == "openQuickSwitch") return kWindowKitActionOpenQuickSwitch;
    if (actionName == "capture_workspace" || actionName == "captureWorkspace") return kWindowKitActionCaptureWorkspace;
    if (actionName == "launch_workspace" || actionName == "launchWorkspace") return kWindowKitActionLaunchWorkspace;
    if (actionName == "import_powertoys_zones") return kWindowKitActionImportPowerToysZones;
    if (actionName == "query_monitors") return kWindowKitActionQueryMonitors;
    if (actionName == "query_runtime_stats") return kWindowKitActionQueryRuntimeStats;
    if (actionName == "show_zones_preview" || actionName == "showZoneOverlayPreview") return kWindowKitActionShowZonesPreview;
    if (actionName == "open_layout_editor" || actionName == "openLayoutEditor" || actionName == "open_layout_hub" || actionName == "openLayoutHub") return kWindowKitActionOpenLayoutEditor;
    if (actionName == "apply_layout_hotkey_digit" || actionName == "applyLayoutHotkeyDigit") return kWindowKitActionApplyLayoutHotkeyDigit;
    if (actionName == "start_workspace_capture" || actionName == "startWorkspaceCapture") return kWindowKitActionStartWorkspaceCapture;
    if (actionName == "preview_border_style" || actionName == "previewBorderStyle") return kWindowKitActionPreviewBorderStyle;
    if (actionName == "open_layout_editor_direct" || actionName == "openLayoutEditorDirect") return kWindowKitActionOpenLayoutEditorDirect;
    if (actionName == "apply_layout_by_id" || actionName == "applyLayoutById") return kWindowKitActionApplyLayoutById;
    if (actionName == "open_workspace_hub" || actionName == "openWorkspaceHub") return kWindowKitActionOpenWorkspaceHub;
    if (actionName == "launch_workspace_item" || actionName == "launchWorkspaceItem") return kWindowKitActionLaunchWorkspaceItem;
    return 0;
}

std::filesystem::path WindowKitController::resolveBinaryPath() const {
    return WinUtils::getExeDirectory() / kWindowKitExeName;
}

std::filesystem::path WindowKitController::resolveRuntimeConfigPath() const {
    return WinUtils::getConfigDirectory() / L"window_kit_runtime.json";
}

std::filesystem::path WindowKitController::resolveActionPayloadPath() const {
    return WinUtils::getConfigDirectory() / L"window_kit_action.json";
}

std::filesystem::path WindowKitController::resolveEditorResultPath() const {
    return WinUtils::getConfigDirectory() / L"window_kit_layout_editor_result.json";
}

std::filesystem::path WindowKitController::resolveWorkspaceCaptureResultPath() const {
    return WinUtils::getConfigDirectory() / L"window_kit_workspace_capture_result.json";
}

std::filesystem::path WindowKitController::resolveQuickSwitchBoundsPath() const {
    return WinUtils::getConfigDirectory() / L"window_kit_quickswitch_bounds.json";
}

std::filesystem::path WindowKitController::resolveWorkspaceDialogJumpPath() const {
    return WinUtils::getConfigDirectory() / L"window_kit_workspace_dialog_jump.json";
}

bool WindowKitController::isBinaryInstalled() const {
    const auto bin = resolveBinaryPath();
    std::error_code ec;
    if (!std::filesystem::is_regular_file(bin, ec) || ec) {
        return false;
    }
    if (hasReparsePoint(bin.parent_path()) || hasReparsePoint(bin)) {
        return false;
    }
    // 提权且正式签名的宿主强制校验独立子进程 Authenticode 签名（未签名本地开发构建不受影响）。
    // 按 (完整路径, 文件体积, 最后修改时间戳, 提权签名门控态) 做内存缓存：
    // 彻底消除每次打开托盘菜单/设置页 (plugins.getAll / windowManager.getSettings) 重复执行 WinVerifyTrust 全文件哈希，
    // 一旦二进制被更新或篡改（体积/时间戳改变）即刻自动失效重验，零安全降级。
    const bool needAuthenticodeGate = WinUtils::isProcessElevated() && isHostSignedForElevatedGate();
    if (!needAuthenticodeGate) {
        return true;
    }

    uint64_t fileSize = 0;
    int64_t lastWriteTicks = 0;
    WIN32_FILE_ATTRIBUTE_DATA fad{};
    const bool hasFileMeta = (GetFileAttributesExW(bin.c_str(), GetFileExInfoStandard, &fad) != FALSE);
    if (hasFileMeta) {
        ULARGE_INTEGER sz{};
        sz.LowPart = fad.nFileSizeLow;
        sz.HighPart = fad.nFileSizeHigh;
        fileSize = sz.QuadPart;
        ULARGE_INTEGER wt{};
        wt.LowPart = fad.ftLastWriteTime.dwLowDateTime;
        wt.HighPart = fad.ftLastWriteTime.dwHighDateTime;
        lastWriteTicks = static_cast<int64_t>(wt.QuadPart);

        std::lock_guard cacheLock(m_binaryVerifyCacheMutex);
        if (m_binaryVerifyCache.elevatedSignedGate == needAuthenticodeGate &&
            m_binaryVerifyCache.fileSize == fileSize &&
            m_binaryVerifyCache.lastWriteTicks == lastWriteTicks &&
            _wcsicmp(m_binaryVerifyCache.path.c_str(), bin.c_str()) == 0) {
            return m_binaryVerifyCache.valid;
        }
    }

    const bool sigValid = WinUtils::hasValidAuthenticodeSignature(bin);
    if (!sigValid) {
        LOG_ERROR("[WindowKit] Rejected unsigned Tools3000_WindowKit.exe in elevated signed host");
    }
    if (hasFileMeta) {
        std::lock_guard cacheLock(m_binaryVerifyCacheMutex);
        m_binaryVerifyCache.path = bin.wstring();
        m_binaryVerifyCache.fileSize = fileSize;
        m_binaryVerifyCache.lastWriteTicks = lastWriteTicks;
        m_binaryVerifyCache.elevatedSignedGate = needAuthenticodeGate;
        m_binaryVerifyCache.valid = sigValid;
    }
    return sigValid;
}

void WindowKitController::normalizeLoadedSnapZonesSettings(nlohmann::json& sz) {
    if (!sz.is_object()) {
        sz = nlohmann::json::object();
    }
    if (!sz.contains("layouts") || !sz["layouts"].is_array() || sz["layouts"].empty()) {
        // 系统预制内置模板不可删除：缺失或空列表时恢复默认 6 大参数化模板
        sz["layouts"] = buildBuiltinZoneLayouts();
    } else {
        // 检测到旧版 builtin-/preset- 模板 ID 且尚无 template_ 新模板时执行一次性升级
        bool hasNewTemplates = false;
        bool hasLegacyBuiltins = false;
        for (const auto& l : sz["layouts"]) {
            if (!l.is_object()) continue;
            const auto id = l.value("id", std::string{});
            if (id.rfind("template_", 0) == 0) {
                hasNewTemplates = true;
            } else if (id.rfind("builtin-", 0) == 0 || id.rfind("preset_", 0) == 0) {
                hasLegacyBuiltins = true;
            }
        }
        if (!hasNewTemplates && hasLegacyBuiltins) {
            nlohmann::json upgraded = buildBuiltinZoneLayouts();
            for (const auto& l : sz["layouts"]) {
                if (l.is_object() && !l.value("builtin", l.value("builtIn", false))) {
                    upgraded.push_back(l);
                }
            }
            sz["layouts"] = std::move(upgraded);
            if (sz.contains("monitorBindings") && sz["monitorBindings"].is_object()) {
                for (auto& [_, val] : sz["monitorBindings"].items()) {
                    if (val.is_string()) {
                        val = mapLegacyBuiltinLayoutId(val.get<std::string>());
                    }
                }
            }
            if (sz.contains("activeLayoutId") && sz["activeLayoutId"].is_string()) {
                sz["activeLayoutId"] = mapLegacyBuiltinLayoutId(sz["activeLayoutId"].get<std::string>());
            }
        }

        const auto builtinDefaults = buildBuiltinZoneLayouts();
        const auto gridDefaultIt = std::find_if(
            builtinDefaults.begin(),
            builtinDefaults.end(),
            [](const nlohmann::json& layout) {
                return layout.is_object() && layout.value("id", std::string{}) == "template_grid";
            });
        for (auto& l : sz["layouts"]) {
            if (!l.is_object() || l.value("id", std::string{}) != "template_grid" ||
                gridDefaultIt == builtinDefaults.end()) {
                continue;
            }
            const std::string kind = l.value("type", std::string{});
            const bool isLegacyGrid =
                kind == "grid" &&
                l.value("zoneCount", 0) == 3 &&
                l.value("rows", 0) == 1 &&
                l.value("columns", 0) == 3;
            const bool isLegacyCanvas =
                kind == "canvas" &&
                l.value("zoneCount", 0) == 3 &&
                l.contains("zones") &&
                l["zones"].is_array() &&
                l["zones"].size() == 3;
            if (!isLegacyGrid && !isLegacyCanvas) {
                continue;
            }
            nlohmann::json upgraded = *gridDefaultIt;
            // 保留用户可能调整过的间距/感应距离/热键/滚轮勾选状态；名称由下方统一恢复为标准内置名
            for (const auto* key : {
                     "showSpacing",
                     "gap",
                     "highlightDistance",
                     "hotkeyDigit",
                     "wheelSwitchEnabled",
                 }) {
                if (l.contains(key)) {
                    upgraded[key] = l[key];
                }
            }
            l = std::move(upgraded);
        }

        // 兜底补齐所有缺失的系统内置模板（防止旧测试版曾删除内置后无法恢复）
        std::unordered_set<std::string> existingIds;
        for (const auto& l : sz["layouts"]) {
            if (!l.is_object()) continue;
            const auto id = l.value("id", std::string{});
            if (!id.empty()) {
                existingIds.insert(id);
            }
        }
        for (const auto& builtin : builtinDefaults) {
            const auto id = builtin.value("id", std::string{});
            if (id.empty()) continue;
            for (auto& l : sz["layouts"]) {
                if (l.is_object() && l.value("id", std::string{}) == id) {
                    l["name"] = builtin["name"];
                }
            }
            if (!existingIds.count(id)) {
                sz["layouts"].push_back(builtin);
            }
        }
    }

    // 清理指向已删除布局的陈旧显示器/虚拟桌面绑定，并回退失效的 activeLayoutId
    std::unordered_set<std::string> validLayoutIds;
    for (const auto& l : sz["layouts"]) {
        if (!l.is_object()) continue;
        const auto id = l.value("id", std::string{});
        if (!id.empty()) validLayoutIds.insert(id);
    }
    if (sz.contains("monitorBindings") && sz["monitorBindings"].is_object()) {
        auto& bindings = sz["monitorBindings"];
        for (auto it = bindings.begin(); it != bindings.end();) {
            if (!it.value().is_string() ||
                !validLayoutIds.count(it.value().get<std::string>())) {
                it = bindings.erase(it);
            } else {
                ++it;
            }
        }
    }
    const auto active = sz.value("activeLayoutId", std::string{});
    if (validLayoutIds.empty()) {
        sz["activeLayoutId"] = std::string{};
    } else if (active.empty() || !validLayoutIds.count(active)) {
        std::string fallback;
        for (const auto& l : sz["layouts"]) {
            if (!l.is_object()) continue;
            const auto id = l.value("id", std::string{});
            if (id.empty()) continue;
            if (fallback.empty()) fallback = id;
            if (l.value("type", std::string{}) != "none") {
                fallback = id;
                break;
            }
        }
        sz["activeLayoutId"] = fallback;
    }
}

void WindowKitController::loadFromConfigLocked() {
    m_settings = buildDefaultSettingsJson();
    m_masterEnabled = false;

    auto& cfg = ConfigManager::instance();
    const auto saved = cfg.get<nlohmann::json>("/windowManager", nlohmann::json::object());
    if (saved.is_object()) {
        if (saved.contains("enabled") && saved["enabled"].is_boolean()) {
            m_masterEnabled = saved["enabled"].get<bool>();
        }
        if (saved.contains("settings") && saved["settings"].is_object()) {
            deepMergeJson(m_settings, saved["settings"]);
        } else {
            // 兼容扁平结构
            for (const auto& [k, v] : saved.items()) {
                if (k == "enabled") continue;
                if (m_settings.contains(k) && m_settings[k].is_object() && v.is_object()) {
                    deepMergeJson(m_settings[k], v);
                }
            }
        }
    }
    if (cfg.has("/plugins/window_manager/enabled")) {
        m_masterEnabled = cfg.get<bool>("/plugins/window_manager/enabled", m_masterEnabled);
    }

    // 若旧配置尚未持久化 windowManager.settings.hotkeys.openWorkspaceHub，则回读 /hotkeys 槽位
    // 以保留老用户自定义热键；全新安装沿用 PowerToys Workspaces 默认快捷键 Win+Ctrl+~。
    const bool savedHasWsHub =
        saved.is_object() &&
        ((saved.contains("settings") && saved["settings"].is_object() &&
          saved["settings"].contains("hotkeys") && saved["settings"]["hotkeys"].is_object() &&
          saved["settings"]["hotkeys"].contains("openWorkspaceHub")) ||
         (saved.contains("hotkeys") && saved["hotkeys"].is_object() &&
          saved["hotkeys"].contains("openWorkspaceHub")));
    const std::string wsHubCfgKey = "/hotkeys/" + std::string(kWindowKitHotkeyNames[13]);
    if (!savedHasWsHub && cfg.has(wsHubCfgKey)) {
        m_settings["hotkeys"]["openWorkspaceHub"] = cfg.get<std::string>(wsHubCfgKey, "Win+Ctrl+~");
    }

    if (!m_settings.contains("snapZones") || !m_settings["snapZones"].is_object()) {
        m_settings["snapZones"] = buildDefaultSettingsJson()["snapZones"];
    }
    normalizeLoadedSnapZonesSettings(m_settings["snapZones"]);
}

void WindowKitController::saveToConfigLocked() const {
    auto& cfg = ConfigManager::instance();
    // /windowManager 下是权威完整快照（含可删除键的 monitorBindings 映射），必须整体替换而非
    // RFC 7396 mergePatch：mergePatch 只深合并对象，缺失键不会从 config.json 删除，
    // 会导致「一键清理」后过期绑定残留在磁盘并在下次重启时复活。
    nlohmann::json wmRoot = nlohmann::json::object();
    wmRoot["enabled"] = m_masterEnabled;
    wmRoot["settings"] = m_settings;
    cfg.set<nlohmann::json>("/windowManager", std::move(wmRoot));
    cfg.set<nlohmann::json>("/plugins/window_manager", nlohmann::json{{"enabled", m_masterEnabled}});
}

nlohmann::json WindowKitController::buildRuntimeStatsLocked() const {
    const bool installed = isBinaryInstalled();
    const bool running = isProcessAliveLocked();

    nlohmann::json activeFeatures = nlohmann::json::array();
    if (m_settings.contains("features") && m_settings["features"].is_object()) {
        for (const auto& [k, v] : m_settings["features"].items()) {
            if (v.is_boolean() && v.get<bool>()) {
                activeFeatures.push_back(k);
            }
        }
    }

    if (!running || !m_processHandle) {
        return {
            {"installed", installed},
            {"running", false},
            {"pid", 0},
            {"workingSetBytes", 0},
            {"privateBytes", 0},
            {"handleCount", 0},
            {"gdiObjects", 0},
            {"userObjects", 0},
            {"pinnedCount", 0},
            {"trayMinimizedCount", 0},
            {"activeFeatures", activeFeatures},
            {"restartCount", m_restartCount},
            {"circuitBreakerTripped", m_circuitBreakerTripped}
        };
    }

    PROCESS_MEMORY_COUNTERS_EX pmc{};
    pmc.cb = sizeof(pmc);
    GetProcessMemoryInfo(m_processHandle, reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&pmc), sizeof(pmc));

    DWORD handles = 0;
    GetProcessHandleCount(m_processHandle, &handles);
    const DWORD gdi = GetGuiResources(m_processHandle, GR_GDIOBJECTS);
    const DWORD user = GetGuiResources(m_processHandle, GR_USEROBJECTS);

    return {
        {"installed", installed},
        {"running", true},
        {"pid", static_cast<uint32_t>(m_processId)},
        {"workingSetBytes", static_cast<uint64_t>(pmc.WorkingSetSize)},
        {"privateBytes", static_cast<uint64_t>(pmc.PrivateUsage)},
        {"handleCount", static_cast<uint32_t>(handles)},
        {"gdiObjects", static_cast<uint32_t>(gdi)},
        {"userObjects", static_cast<uint32_t>(user)},
        {"pinnedCount", 0},
        {"trayMinimizedCount", 0},
        {"activeFeatures", activeFeatures},
        {"restartCount", m_restartCount},
        {"circuitBreakerTripped", m_circuitBreakerTripped}
    };
}

nlohmann::json WindowKitController::buildResponseJsonLocked() const {
    const auto stats = buildRuntimeStatsLocked();
    return {
        {"enabled", m_masterEnabled},
        {"running", stats.value("running", false)},
        {"exeAvailable", stats.value("installed", false)},
        {"circuitBreakerTripped", m_circuitBreakerTripped},
        {"runtimeStats", stats},
        {"settings", m_settings.is_object() && !m_settings.empty() ? m_settings : buildDefaultSettingsJson()}
    };
}

nlohmann::json WindowKitController::buildRustRuntimePayloadLocked(const std::string& traceId) const {
    auto& cfg = ConfigManager::instance();
    const std::string theme = cfg.get<std::string>("/general/theme", "system");
    const std::string accentColor = resolveAccentHex(cfg.get<std::string>("/general/accentColor", "blue"));
    const std::string logLevel = cfg.get<std::string>("/general/logLevel", Logger::kDefaultLogLevel);

    const auto& s = m_settings;
    const auto features = s.value("features", nlohmann::json::object());
    const auto sz = s.value("snapZones", nlohmann::json::object());
    const auto qs = s.value("quickSwitch", nlohmann::json::object());
    const auto aot = s.value("alwaysOnTop", nlohmann::json::object());
    const auto op = s.value("opacity", nlohmann::json::object());
    const auto ad = s.value("altDrag", nlohmann::json::object());
    const auto fb = s.value("focusBorder", nlohmann::json::object());
    const auto mm = s.value("multiMonitor", nlohmann::json::object());
    const auto ws = s.value("workspaces", nlohmann::json::object());

    // 严格按模块物理隔离排除名单：snapZones.excludedApps 与 altDrag.excludedApps 独立下发，
    // 绝不混入顶层 excludedApps 误伤 QuickSwitch / Workspaces / MultiMonitor
    auto sanitizeExcluded = [](const nlohmann::json& arr) -> nlohmann::json {
        nlohmann::json out = nlohmann::json::array();
        if (!arr.is_array()) return out;
        for (const auto& item : arr) {
            if (item.is_string() && !item.get<std::string>().empty()) {
                out.push_back(item.get<std::string>());
            }
        }
        return out;
    };
    const nlohmann::json globalExcluded = nlohmann::json::array();
    const nlohmann::json snapExcluded = sanitizeExcluded(sz.value("excludedApps", nlohmann::json::array()));
    const nlohmann::json altDragExcluded = sanitizeExcluded(ad.value("excludedApps", nlohmann::json::array()));

    // 转换 SnapZones 布局列表为 Rust Schema v3 精确格式
    nlohmann::json rustLayouts = nlohmann::json::array();
    std::string firstLayoutId = "template_priority_grid";
    if (sz.contains("layouts") && sz["layouts"].is_array()) {
        for (const auto& l : sz["layouts"]) {
            auto translated = translateLayoutToRust(l);
            if (translated.is_object() && !translated.value("id", std::string{}).empty()) {
                if (rustLayouts.empty() && translated.value("type", std::string{}) != "none") {
                    firstLayoutId = translated["id"].get<std::string>();
                }
                rustLayouts.push_back(std::move(translated));
            }
        }
    }
    const std::string configuredActiveLayout = sz.value("activeLayoutId", std::string{});
    const std::string activeLayoutId = configuredActiveLayout.empty() ? firstLayoutId : configuredActiveLayout;

    std::string triggerMode = sz.value("triggerMode", std::string("shift"));
    if (triggerMode == "edge") triggerMode = "top_edge";

    const double overlayOpacityPct = sz.value("overlayOpacity", 70.0);
    const double highlightOpacity = std::clamp(overlayOpacityPct / 100.0 * 0.45, 0.08, 0.80);

    nlohmann::json rustQuickSwitch = {
        {"replaceAltTab", qs.value("replaceAltTab", true)},
        {"sameAppEnabled", qs.value("sameAppEnabled", false)},
        {"sameAppHotkey", qs.value("sameAppHotkey", std::string("Alt+`"))},
        {"showLivePreview", qs.value("showPreview", true)},
        {"previewInDesktopPosition", qs.value("previewInDesktopPosition", false)},
        {"showAllMonitors", !qs.value("currentMonitorOnly", false)},
        {"currentDesktopOnly", qs.value("currentDesktopOnly", true)},
        {"showProcessBadge", true},
        {"showAppNames", qs.value("showAppNames", false)},
        {"showNumbers", qs.value("showNumbers", true)},
        {"density", qs.value("density", std::string("comfortable"))},
        {"largeIcons", qs.value("largeIcons", true)},
        {"visibleBorders", qs.value("visibleBorders", true)},
        {"enablePinyinSearch", qs.value("enablePinyinSearch", true)},
        {"includeMinimized", true},
        {"rememberBounds", qs.value("rememberBounds", true)},
        {"listWidthRatio", qs.value("listWidthRatio", 0.34)},
        {"customMonitorId", qs.value("customMonitorId", std::string{})}
    };
    if (qs.contains("customWidthDip") && qs["customWidthDip"].is_number()) {
        rustQuickSwitch["customWidthDip"] = qs["customWidthDip"];
    }
    if (qs.contains("customHeightDip") && qs["customHeightDip"].is_number()) {
        rustQuickSwitch["customHeightDip"] = qs["customHeightDip"];
    }
    if (qs.contains("customRelRect") && qs["customRelRect"].is_object()) {
        rustQuickSwitch["customRelRect"] = qs["customRelRect"];
    }

    const uint32_t mutedSnapshot = m_mutedFlags.load(std::memory_order_acquire);

    return {
        {"schemaVersion", 3},
        {"traceId", traceId},
        {"enabled", m_masterEnabled},
        {"fullscreenMuted", (mutedSnapshot & 0x01u) != 0},
        {"remoteMuted", (mutedSnapshot & 0x02u) != 0},
        {"theme", theme},
        {"accentColor", accentColor},
        {"uiLang", resolveEffectiveUiLangShort()},
        {"logDir", WinUtils::pathToUtf8(WinUtils::getLogDirectory())},
        {"logLevel", logLevel},
        {"excludedApps", globalExcluded},
        {"features", features},
        {"quickSwitch", std::move(rustQuickSwitch)},
        {"snapZones", {
            {"triggerMode", triggerMode},
            {"edgeThresholdPx", sz.value("edgeThresholdPx", 20)},
            {"zoneGap", sz.value("zoneGap", 16)},
            {"highlightOpacity", highlightOpacity},
            {"showZoneNumbers", sz.value("showZoneNumbers", true)},
            {"allowMultiZoneSpan", sz.value("spanMultipleZones", true)},
            {"rememberLastZone", sz.value("rememberLastZone", true)},
            {"restoreOriginalSize", sz.value("restoreOriginalSize", true)},
            {"perVirtualDesktop", sz.value("perVirtualDesktop", false)},
            {"showOnAllMonitors", sz.value("showOnAllMonitors", false)},
            {"scrollWheelSwitchLayout", sz.value("scrollWheelSwitchLayout", true)},
            {"overrideWinArrows", sz.value("overrideWinArrows", false)},
            {"moveByPosition", sz.value("moveByPosition", false)},
            {"excludedApps", snapExcluded},
            {"activeLayoutId", activeLayoutId},
            {"monitorBindings", sz.value("monitorBindings", nlohmann::json::object())},
            {"layouts", rustLayouts}
        }},
        {"alwaysOnTop", {
            {"showBorder", aot.value("showBorder", true)},
            {"borderColor", aot.value("borderColor", std::string("#0ea5e9"))},
            {"borderWidth", aot.value("borderThickness", 2)}
        }},
        {"opacity", {
            {"stepPercent", op.value("stepPercent", 10)},
            {"minPercent", op.value("minPercent", 25)},
            {"altWheelEnabled", op.value("wheelOnTitlebar", true)}
        }},
        {"altDrag", {
            {"bringToFront", true},
            {"modifier", ad.value("modifier", std::string("alt"))},
            {"snapToZones", ad.value("snapToZones", true)},
            {"snapToEdges", ad.value("snapToEdges", true)},
            {"excludedApps", altDragExcluded}
        }},
        {"focusBorder", {
            {"borderColor", fb.value("color", std::string("#8b5cf6"))},
            {"borderWidth", fb.value("thickness", 2)},
            {"cornerRadius", fb.value("cornerRadius", 10)},
            {"opacity", 0.90}
        }},
        {"multiMonitor", {
            {"keepProportionalSize", true},
            {"centerNewWindows", mm.value("centerNewWindows", false)},
            {"enableTrayMinimize", mm.value("enableTrayMinimize", true)}
        }},
        {"workspaces", {
            {"minimizeUnrelated", ws.value("minimizeUnrelated", false)},
            {"unrelatedAction", ws.value("unrelatedAction", std::string(ws.value("minimizeUnrelated", false) ? "minimize" : "keep"))},
            {"items", ws.value("items", nlohmann::json::array())}
        }}
    };
}

bool WindowKitController::writeRuntimeConfigAtomicLocked(const std::string& traceId) const {
    const auto cfgDir = WinUtils::getConfigDirectory();
    std::error_code ec;
    std::filesystem::create_directories(cfgDir, ec);
    const auto target = resolveRuntimeConfigPath();
    const std::string serialized =
        buildRustRuntimePayloadLocked(traceId).dump(2, ' ', false, nlohmann::json::error_handler_t::replace);
    return WinUtils::atomicWriteFileWithFlush(target.wstring(), serialized);
}

bool WindowKitController::isProcessAliveLocked() const noexcept {
    if (!m_processHandle) return false;
    DWORD exitCode = 0;
    if (!GetExitCodeProcess(m_processHandle, &exitCode)) {
        return false;
    }
    return exitCode == STILL_ACTIVE;
}

HWND WindowKitController::findManagedControlWindowLocked() const noexcept {
    if (m_processId == 0) return nullptr;
    HWND cursor = nullptr;
    for (;;) {
        cursor = FindWindowExW(nullptr, cursor, kWindowKitControlClassName, nullptr);
        if (!cursor) break;
        DWORD pid = 0;
        GetWindowThreadProcessId(cursor, &pid);
        if (pid == m_processId) {
            return cursor;
        }
    }
    return nullptr;
}

HWND WindowKitController::waitForManagedControlWindowLocked(DWORD maxWaitMs) const noexcept {
    HWND ctrl = findManagedControlWindowLocked();
    if (ctrl && IsWindow(ctrl)) return ctrl;
    const ULONGLONG deadline = GetTickCount64() + maxWaitMs;
    while (GetTickCount64() < deadline && isProcessAliveLocked()) {
        Sleep(10);
        ctrl = findManagedControlWindowLocked();
        if (ctrl && IsWindow(ctrl)) return ctrl;
    }
    return nullptr;
}

bool WindowKitController::postControlMessageLocked(UINT msg, WPARAM wp, LPARAM lp, bool waitIfJustStarted) const noexcept {
    if (!isProcessAliveLocked()) return false;
    HWND ctrl = waitIfJustStarted ? waitForManagedControlWindowLocked(2500) : findManagedControlWindowLocked();
    if (ctrl && IsWindow(ctrl)) {
        // 派发交互动作前显式授予子进程前台焦点切换权，彻底打通 Windows 11 跨进程 ForegroundLock
        if (msg == kWindowKitMsgExecAction && m_processId != 0) {
            AllowSetForegroundWindow(m_processId);
        }
        // 铁律：永远仅用异步 PostMessageW，绝不调用 SendMessageW 造成宿主阻塞连坐
        return PostMessageW(ctrl, msg, wp, lp) != FALSE;
    }
    return false;
}

bool WindowKitController::launchManagedProcessLocked(const std::string& traceId) {
    if (ProcessShutdownCoordinator::instance().isOsShutdownInProgress()) {
        return false;
    }
    if (isProcessAliveLocked()) {
        return true;
    }
    if (m_processHandle) {
        CloseHandle(m_processHandle);
        m_processHandle = nullptr;
        m_processId = 0;
    }

    if (!isBinaryInstalled()) {
        LOG_WARN("[WindowKit] Binary missing or rejected, skipping launch");
        return false;
    }

    if (!writeRuntimeConfigAtomicLocked(traceId)) {
        LOG_ERROR("[WindowKit] Failed to write runtime config file");
        return false;
    }

    // 先行创建 64B 跨进程无锁共享输入协调区，确保 WindowKit 首个钩子事件即可零延迟映射协同
    SharedInputCoherence::instance().ensureHostCreated();
    SharedInputCoherence::instance().clearQuickSwitchFlags();

    ensurePortableDataRootEnvironment();

    const auto exePath = resolveBinaryPath();
    const auto cfgPath = resolveRuntimeConfigPath();
    std::wstring cmdLine = L"\"";
    cmdLine += exePath.wstring();
    cmdLine += L"\" --managed --config \"";
    cmdLine += cfgPath.wstring();
    cmdLine += L"\" --parent-pid ";
    cmdLine += std::to_wstring(GetCurrentProcessId());

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;

    PROCESS_INFORMATION pi{};
    const BOOL ok = CreateProcessW(
        exePath.c_str(),
        cmdLine.data(),
        nullptr,
        nullptr,
        FALSE,
        CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
        nullptr,
        exePath.parent_path().c_str(),
        &si,
        &pi);

    if (!ok) {
        LOG_ERROR("[WindowKit] CreateProcessW failed, error={}", GetLastError());
        return false;
    }

    WinUtils::assignProcessToCurrentJob(pi.hProcess);
    CloseHandle(pi.hThread);
    m_processHandle = pi.hProcess;
    m_processId = pi.dwProcessId;
    LOG_INFO("[WindowKit] Launched managed process pid={} traceId={}", m_processId, traceId);
    return true;
}

void WindowKitController::stopManagedProcessLocked(DWORD gracefulTimeoutMs) {
    if (!m_processHandle) {
        m_processId = 0;
        return;
    }
    const DWORD pid = m_processId;
    if (isProcessAliveLocked()) {
        postControlMessageLocked(kWindowKitMsgGracefulShutdown, 0, 0);
        const DWORD waitRes = WaitForSingleObject(m_processHandle, gracefulTimeoutMs);
        if (waitRes != WAIT_OBJECT_0 && isProcessAliveLocked()) {
            LOG_WARN("[WindowKit] Graceful shutdown timed out after {}ms (pid={}); forcing termination",
                     gracefulTimeoutMs, pid);
            TerminateProcess(m_processHandle, 0);
            WaitForSingleObject(m_processHandle, 500);
        }
    }
    CloseHandle(m_processHandle);
    m_processHandle = nullptr;
    m_processId = 0;
    SharedInputCoherence::instance().clearQuickSwitchFlags();
    LOG_INFO("[WindowKit] Managed process stopped cleanly (pid={})", pid);
}

void WindowKitController::startWatchdogLocked() {
    std::lock_guard wLock(m_watchdogLifecycleMutex);
    if (m_watchdogRunning.load(std::memory_order_acquire)) {
        if (m_watchdogWakeEvent) {
            SetEvent(m_watchdogWakeEvent);
        }
        return;
    }
    if (!m_watchdogWakeEvent) {
        m_watchdogWakeEvent = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    } else {
        ResetEvent(m_watchdogWakeEvent);
    }
    m_watchdogRunning.store(true, std::memory_order_release);
    m_watchdogThread.startChained([this]() { watchdogLoop(); });
}

void WindowKitController::stopWatchdog() {
    HANDLE wakeToClose = nullptr;
    {
        std::lock_guard wLock(m_watchdogLifecycleMutex);
        const bool wasRunning = m_watchdogRunning.exchange(false, std::memory_order_acq_rel);
        if (m_watchdogWakeEvent) {
            SetEvent(m_watchdogWakeEvent);
        }
        m_watchdogCv.notify_all();
        if (!wasRunning && !m_watchdogThread.joinable()) {
            if (m_watchdogWakeEvent) {
                CloseHandle(m_watchdogWakeEvent);
                m_watchdogWakeEvent = nullptr;
            }
            return;
        }
    }
    m_watchdogThread.join();
    {
        std::lock_guard wLock(m_watchdogLifecycleMutex);
        if (!m_watchdogRunning.load(std::memory_order_acquire) && m_watchdogWakeEvent) {
            wakeToClose = m_watchdogWakeEvent;
            m_watchdogWakeEvent = nullptr;
        }
    }
    if (wakeToClose) {
        CloseHandle(wakeToClose);
    }
}

void WindowKitController::watchdogLoop() {
    struct WatchdogRunningGuard {
        std::atomic<bool>& running;
        ~WatchdogRunningGuard() noexcept {
            running.store(false, std::memory_order_release);
        }
    } runningGuard{m_watchdogRunning};

    while (m_watchdogRunning.load(std::memory_order_acquire)) {
        HANDLE waitHandle = nullptr;
        HANDLE wakeEvent = nullptr;
        {
            std::lock_guard lock(m_mutex);
            if (!m_shouldRun.load(std::memory_order_acquire) || m_circuitBreakerTripped) {
                break;
            }
            if (m_processHandle) {
                DuplicateHandle(
                    GetCurrentProcess(),
                    m_processHandle,
                    GetCurrentProcess(),
                    &waitHandle,
                    SYNCHRONIZE,
                    FALSE,
                    0);
            }
        }
        {
            std::lock_guard wLock(m_watchdogLifecycleMutex);
            wakeEvent = m_watchdogWakeEvent;
        }

        if (!waitHandle) {
            std::unique_lock cvLock(m_watchdogCvMutex);
            m_watchdogCv.wait_for(cvLock, std::chrono::milliseconds(500), [this]() {
                return !m_watchdogRunning.load(std::memory_order_acquire);
            });
            continue;
        }

        // 事件驱动零唤醒阻塞：同时监听子进程句柄与停止/重连信号，稳态 0 次/秒唤醒、0 句柄抖动
        DWORD waitRes = WAIT_TIMEOUT;
        if (wakeEvent) {
            HANDLE handles[2] = { wakeEvent, waitHandle };
            waitRes = WaitForMultipleObjects(2, handles, FALSE, INFINITE);
        } else {
            waitRes = WaitForSingleObject(waitHandle, 500);
        }
        CloseHandle(waitHandle);
        if (!m_watchdogRunning.load(std::memory_order_acquire) ||
            m_shuttingDown.load(std::memory_order_acquire)) {
            break;
        }
        const bool processExited = wakeEvent ? (waitRes == WAIT_OBJECT_0 + 1) : (waitRes == WAIT_OBJECT_0);
        if (!processExited) {
            continue;
        }
        if (ProcessShutdownCoordinator::instance().isOsShutdownInProgress()) {
            LOG_INFO("[WindowKit] Managed process exited during OS shutdown; suppressing crash recovery");
            if (ProcessShutdownCoordinator::instance().state() == ShutdownState::FastShutdownExecuting) {
                break;
            }
            std::unique_lock cvLock(m_watchdogCvMutex);
            m_watchdogCv.wait_for(cvLock, std::chrono::milliseconds(200), [this]() {
                return !m_watchdogRunning.load(std::memory_order_acquire) ||
                       !ProcessShutdownCoordinator::instance().isOsShutdownInProgress();
            });
            continue;
        }

        bool shouldRestart = false;
        int backoffMs = 1000;
        bool recoverCaptureSettings = false;
        bool recoverEditorSettings = false;
        {
            std::lock_guard lock(m_mutex);
            if (!m_shouldRun.load(std::memory_order_acquire) || m_shuttingDown.load(std::memory_order_acquire)) {
                break;
            }
            if (isProcessAliveLocked()) {
                continue;
            }
            SharedInputCoherence::instance().clearQuickSwitchFlags();
            recoverCaptureSettings = m_pendingCaptureRestoreSettings.exchange(false, std::memory_order_acq_rel);
            recoverEditorSettings = m_pendingEditorRestoreSettings.exchange(false, std::memory_order_acq_rel);
            const auto now = std::chrono::steady_clock::now();
            while (!m_recentCrashTimes.empty() &&
                   std::chrono::duration_cast<std::chrono::seconds>(now - m_recentCrashTimes.front()).count() >
                       kCrashWindowSeconds) {
                m_recentCrashTimes.pop_front();
            }
            m_recentCrashTimes.push_back(now);

            if (m_recentCrashTimes.size() > kMaxCrashesInWindow) {
                m_circuitBreakerTripped = true;
                if (m_processHandle) {
                    CloseHandle(m_processHandle);
                    m_processHandle = nullptr;
                    m_processId = 0;
                }
                LOG_ERROR("[WindowKit] Crash circuit breaker tripped ({} unexpected exits in {}s); staying degraded to protect host",
                          m_recentCrashTimes.size(), kCrashWindowSeconds);
            } else {
                shouldRestart = true;
                backoffMs = (m_recentCrashTimes.size() == 1) ? 1000 : 3000;
                ++m_restartCount;
                LOG_WARN("[WindowKit] Managed process exited unexpectedly; scheduling backoff restart #{} in {}ms",
                         m_restartCount, backoffMs);
            }
        }

        if (recoverCaptureSettings || recoverEditorSettings) {
            if (HWND hostHwnd = FindWindowW(kWindowKitHostMessageWindowClassName, nullptr);
                hostHwnd && IsWindow(hostHwnd)) {
                if (recoverCaptureSettings) {
                    const UINT msgId = RegisterWindowMessageW(kWindowKitWorkspaceCaptureResultMsgName);
                    if (msgId != 0) {
                        PostMessageW(hostHwnd, msgId, 0 /* captured=false */, 1 /* restoreSettings=true */);
                    }
                    LOG_WARN("[WindowKit] Restored hidden settings window after unexpected exit during workspace capture");
                }
                if (recoverEditorSettings) {
                    const UINT msgId = RegisterWindowMessageW(kWindowKitEditorResultMsgName);
                    if (msgId != 0) {
                        PostMessageW(hostHwnd, msgId, 0 /* saved=false */, 1 /* restoreSettings=true */);
                    }
                    LOG_WARN("[WindowKit] Restored hidden settings window after unexpected exit during layout editor");
                }
            }
        }

        if (!shouldRestart) {
            pushStateChangedEvents();
            break;
        }

        {
            std::unique_lock cvLock(m_watchdogCvMutex);
            m_watchdogCv.wait_for(cvLock, std::chrono::milliseconds(backoffMs), [this]() {
                return !m_watchdogRunning.load(std::memory_order_acquire);
            });
        }
        if (!m_watchdogRunning.load(std::memory_order_acquire) ||
            m_shuttingDown.load(std::memory_order_acquire)) {
            break;
        }
        if (ProcessShutdownCoordinator::instance().isOsShutdownInProgress()) {
            if (ProcessShutdownCoordinator::instance().state() == ShutdownState::FastShutdownExecuting) {
                break;
            }
            continue;
        }

        {
            std::lock_guard lock(m_mutex);
            if (m_shouldRun.load(std::memory_order_acquire) && !m_circuitBreakerTripped && !isProcessAliveLocked()) {
                launchManagedProcessLocked(TraceId::generate());
            }
        }
        pushStateChangedEvents();
    }
}

void WindowKitController::unregisterAllHotkeys() {
    auto& hm = HotkeyManager::instance();
    for (const char* name : kWindowKitHotkeyNames) {
        hm.unregisterHotkey(name);
    }
    for (int d = 0; d <= 9; ++d) {
        hm.unregisterHotkey("WindowKit: Layout Hotkey " + std::to_string(d));
    }
    for (const auto& [regName, _] : m_registeredHotkeys) {
        hm.unregisterHotkey(regName);
    }
    m_registeredHotkeys.clear();
}

void WindowKitController::syncHotkeysLocked() {
    struct DesiredHotkey {
        std::string binding;
        std::string action;
        nlohmann::json arg;
    };
    std::map<std::string, DesiredHotkey> desired;
    const auto hotkeys = m_settings.value("hotkeys", nlohmann::json::object());

    // 仅当「窗口管理」主开关开启时，注册工作区快捷面板及各已启用子功能热键；
    // 关闭主开关时 desired 保持为空，自动物理卸下全部 WindowKit:* OS 热键并从快捷键一览表实时隐藏。
    if (m_masterEnabled) {
        std::string wsHubBinding = hotkeys.value("openWorkspaceHub", std::string{"Win+Ctrl+~"});
        if (!hotkeys.contains("openWorkspaceHub")) {
            wsHubBinding = ConfigManager::instance().get<std::string>(
                "/hotkeys/" + std::string(kWindowKitHotkeyNames[13]), "Win+Ctrl+~");
        }
        desired.emplace(
            kWindowKitHotkeyNames[13],
            DesiredHotkey{wsHubBinding, "open_workspace_hub", nullptr});
    }

    if (hasAnyActiveFeature(m_masterEnabled, m_settings)) {
        const auto& features = m_settings["features"];

        auto collectIfEnabled = [&](const char* featureKey, const char* hkKey, const char* regName, const char* actionName) {
            if (!features.value(featureKey, false)) return;
            const std::string binding = hotkeys.value(hkKey, std::string{});
            desired.emplace(regName, DesiredHotkey{binding, std::string(actionName), nullptr});
        };

        collectIfEnabled("alwaysOnTop", "toggleAlwaysOnTop", kWindowKitHotkeyNames[0], "toggle_always_on_top");
        collectIfEnabled("snapZones", "moveNextZone", kWindowKitHotkeyNames[1], "move_next_zone");
        collectIfEnabled("snapZones", "movePrevZone", kWindowKitHotkeyNames[2], "move_prev_zone");
        collectIfEnabled("snapZones", "restoreFromZone", kWindowKitHotkeyNames[3], "restore_from_zone");
        collectIfEnabled("multiMonitor", "moveNextMonitor", kWindowKitHotkeyNames[4], "move_next_monitor");
        collectIfEnabled("multiMonitor", "rescueOffscreen", kWindowKitHotkeyNames[5], "rescue_offscreen");
        collectIfEnabled("multiMonitor", "minimizeToTray", kWindowKitHotkeyNames[6], "minimize_to_tray");
        collectIfEnabled("multiMonitor", "restoreAllTray", kWindowKitHotkeyNames[7], "restore_all_tray");
        collectIfEnabled("opacity", "opacityUp", kWindowKitHotkeyNames[8], "opacity_up");
        collectIfEnabled("opacity", "opacityDown", kWindowKitHotkeyNames[9], "opacity_down");
        collectIfEnabled("opacity", "opacityReset", kWindowKitHotkeyNames[10], "opacity_reset");
        collectIfEnabled("snapZones", "openLayoutEditor", kWindowKitHotkeyNames[11], "open_layout_editor");
        // 若已启用 Track A「接管全局 Alt+Tab」，禁止将 Alt+Tab 重复注册给 openQuickSwitch 宿主热键，
        // 避免宿主提前截胡走锁定搜索态 toggle_programmatic，破坏按住 Alt 连续 Tab + 松手自动切换。
        if (features.value("quickSwitch", false)) {
            std::string qsBinding = hotkeys.value("openQuickSwitch", std::string{});
            const bool replaceAltTabOn =
                m_settings.contains("quickSwitch") && m_settings["quickSwitch"].is_object()
                    ? m_settings["quickSwitch"].value("replaceAltTab", true)
                    : true;
            if (replaceAltTabOn && !qsBinding.empty()) {
                std::string compactLower;
                compactLower.reserve(qsBinding.size());
                for (unsigned char c : qsBinding) {
                    if (!std::isspace(c)) {
                        compactLower.push_back(static_cast<char>(std::tolower(c)));
                    }
                }
                if (compactLower == "alt+tab" || compactLower == "alt+shift+tab") {
                    qsBinding.clear();
                }
            }
            desired.emplace(
                kWindowKitHotkeyNames[12],
                DesiredHotkey{qsBinding, std::string("open_quick_switch"), nullptr});
        }

        // 为绑定了 0..9 快捷数字的自定义布局动态注册 Win+Ctrl+Alt+{digit}
        if (features.value("snapZones", false) &&
            m_settings.contains("snapZones") && m_settings["snapZones"].is_object() &&
            m_settings["snapZones"].contains("layouts") && m_settings["snapZones"]["layouts"].is_array()) {
            for (const auto& lay : m_settings["snapZones"]["layouts"]) {
                if (!lay.is_object() || !lay.contains("hotkeyDigit") || !lay["hotkeyDigit"].is_number_integer()) {
                    continue;
                }
                const int digit = lay["hotkeyDigit"].get<int>();
                if (digit < 0 || digit > 9) continue;
                const std::string regName = "WindowKit: Layout Hotkey " + std::to_string(digit);
                const std::string binding = "Ctrl+Alt+Win+" + std::to_string(digit);
                desired[regName] = DesiredHotkey{binding, "apply_layout_hotkey_digit", nlohmann::json(digit)};
            }
        }
    }

    // 快照 Diff 去重：若目标热键集合与当前已注册集合 100% 一致，直接跳过，避免调滑块/切开关狂刷热键日志
    std::map<std::string, std::string> nextSnapshot;
    for (const auto& [regName, info] : desired) {
        nextSnapshot.emplace(regName, info.binding);
    }
    if (nextSnapshot == m_registeredHotkeys) {
        return;
    }

    auto& hm = HotkeyManager::instance();
    // 1. 仅注销已移除或快捷键变更的条目
    for (const auto& [regName, oldBinding] : m_registeredHotkeys) {
        const auto it = nextSnapshot.find(regName);
        if (it == nextSnapshot.end() || it->second != oldBinding) {
            hm.unregisterHotkey(regName);
        }
    }
    // 2. 仅注册新增或快捷键变更的条目（支持空槽位登记在总览可见）
    std::map<std::string, std::string> actualSnapshot;
    for (const auto& [regName, info] : desired) {
        const auto oldIt = m_registeredHotkeys.find(regName);
        if (oldIt != m_registeredHotkeys.end() && oldIt->second == info.binding) {
            actualSnapshot.emplace(regName, info.binding);
            continue;
        }
        const std::string act = info.action;
        const nlohmann::json argCopy = info.arg;
        if (info.binding.empty()) {
            hm.registerHotkey(regName, HotkeyDef{}, [act, argCopy]() {
                WindowKitController::instance().execAction(act, argCopy);
            });
            actualSnapshot.emplace(regName, std::string{});
        } else if (auto parsed = HotkeyDef::fromString(info.binding)) {
            hm.registerHotkey(regName, *parsed, [act, argCopy]() {
                WindowKitController::instance().execAction(act, argCopy);
            });
            actualSnapshot.emplace(regName, info.binding);
        }
    }
    m_registeredHotkeys = std::move(actualSnapshot);
}

void WindowKitController::reconcileProcessStateLocked(bool allowResetBreaker) {
    const bool wantRun = hasAnyActiveFeature(m_masterEnabled, m_settings);
    m_shouldRun.store(wantRun, std::memory_order_release);

    if (allowResetBreaker) {
        m_circuitBreakerTripped = false;
        m_recentCrashTimes.clear();
    }

    syncHotkeysLocked();

    if (!wantRun) {
        stopManagedProcessLocked(kGracefulShutdownTimeoutMs);
        return;
    }

    if (m_circuitBreakerTripped) {
        return;
    }

    const std::string traceId = TraceId::current().empty() ? TraceId::generate() : TraceId::current();
    if (isProcessAliveLocked()) {
        if (writeRuntimeConfigAtomicLocked(traceId)) {
            postControlMessageLocked(kWindowKitMsgReloadConfig, 0, 0);
        }
    } else {
        launchManagedProcessLocked(traceId);
    }
}

void WindowKitController::initialize() {
    bool shouldWatch = false;
    {
        std::lock_guard lock(m_mutex);
        if (m_initialized) return;
        m_shuttingDown.store(false, std::memory_order_release);
        loadFromConfigLocked();
        reconcileProcessStateLocked(true);
        shouldWatch = m_shouldRun.load(std::memory_order_acquire) && isProcessAliveLocked();
        m_initialized = true;
    }
    if (shouldWatch) {
        startWatchdogLocked();
        LOG_INFO("[WindowKit] Controller initialized with active features");
    } else {
        LOG_DEBUG("[WindowKit] Controller initialized in default-off zero-footprint mode");
    }
}

void WindowKitController::shutdown() { shutdownInternal(/*unregisterHotkeys=*/true); }
void WindowKitController::shutdownInternal(bool unregisterHotkeys) {
    m_shuttingDown.store(true, std::memory_order_release);
    m_shouldRun.store(false, std::memory_order_release);
    stopWatchdog();
    if (unregisterHotkeys) unregisterAllHotkeys();
    std::lock_guard lock(m_mutex);
    stopManagedProcessLocked(kGracefulShutdownTimeoutMs);
    m_initialized = false;
}

nlohmann::json WindowKitController::getSettingsJson() const {
    std::lock_guard lock(m_mutex);
    return buildResponseJsonLocked();
}

nlohmann::json WindowKitController::updateSettings(const nlohmann::json& params) {
    if (!params.is_object()) {
        return {{"success", false}, {"error", "invalid params"}};
    }

    // 锁外前置校验所有提交的热键字段（避免在持 m_mutex 期间跨线程派发 checkConflict 引发锁序反转，
    // 且一旦存在非法/系统保留/冲突热键，立即拒绝并回传原因，绝不静默覆写配置）
    const nlohmann::json* incomingHotkeys = nullptr;
    if (params.contains("settings") && params["settings"].is_object() &&
        params["settings"].contains("hotkeys") && params["settings"]["hotkeys"].is_object()) {
        incomingHotkeys = &params["settings"]["hotkeys"];
    } else if (params.contains("hotkeys") && params["hotkeys"].is_object()) {
        incomingHotkeys = &params["hotkeys"];
    }
    if (incomingHotkeys != nullptr) {
        auto& hm = HotkeyManager::instance();
        std::unordered_map<std::string, std::string> batchCanonicalToKey;
        for (const auto& [hkKey, hkVal] : incomingHotkeys->items()) {
            if (!hkVal.is_string()) {
                return {
                    {"success", false},
                    {"error", "invalid hotkey"},
                    {"hotkeyKey", hkKey}
                };
            }
            const std::string raw = hkVal.get<std::string>();
            if (raw.empty()) {
                continue;
            }
            const auto parsed = HotkeyDef::fromString(raw);
            if (!parsed || !parsed->isSafe()) {
                return {
                    {"success", false},
                    {"error", "invalid hotkey"},
                    {"conflictType", "unsafe"},
                    {"hotkeyKey", hkKey},
                    {"hotkey", raw}
                };
            }
            if (HotkeyManager::classifySafety(*parsed) == HotkeySafetyLevel::HardBlocked) {
                return {{"success", false}, {"error", "system_reserved_hotkey"}, {"safetyLevel", "hard_blocked"},
                        {"conflictType", "unsafe"}, {"hotkeyKey", hkKey}, {"hotkey", raw}};
            }
            const std::string canonical = parsed->toString();
            if (const auto dupIt = batchCanonicalToKey.find(canonical); dupIt != batchCanonicalToKey.end()) {
                return {{"success", false},
                        {"error", UiI18n::trFmtUtf8("与 [{0}] 冲突", "Conflicts with [{0}]", {dupIt->second})},
                        {"conflictType", "internal"}, {"conflictWith", dupIt->second},
                        {"hotkeyKey", hkKey}, {"hotkey", canonical}};
            }
            batchCanonicalToKey.emplace(canonical, hkKey);

            const char* regNamePtr = mapWindowKitConfigKeyToRegName(hkKey);
            const std::string currentRegName = regNamePtr ? std::string(regNamePtr) : std::string{};
            const auto conflict = hm.checkConflict(*parsed, currentRegName);
            if (conflict.hasConflict) {
                return {{"success", false},
                        {"error", conflict.conflictWith.empty() ? std::string("hotkey conflict") : conflict.conflictWith},
                        {"conflictType", conflict.conflictType}, {"conflictWith", conflict.conflictWith},
                        {"hotkeyKey", hkKey}, {"hotkey", canonical}};
            }
        }
    }
    if (const auto sameAppErr = HotkeyConflictValidator::validateQuickSwitchSameAppHotkey(params)) {
        return *sameAppErr;
    }

    bool shouldWatch = false;
    bool stopWatch = false;
    nlohmann::json response;
    {
        std::lock_guard lock(m_mutex);
        if (!m_initialized) {
            loadFromConfigLocked();
            m_initialized = true;
        }
        if (params.contains("enabled") && params["enabled"].is_boolean()) {
            m_masterEnabled = params["enabled"].get<bool>();
        }
        // 仅当本次更新显式提交了完整 layouts 数组（删除/编辑布局）时，才按新布局集清理陈旧绑定；
        // 普通局部更新（如仅改绑定/开关）不得误清引用其他布局的绑定。
        const nlohmann::json* submittedSnapZones = nullptr;
        if (params.contains("settings") && params["settings"].is_object() &&
            params["settings"].contains("snapZones") && params["settings"]["snapZones"].is_object()) {
            submittedSnapZones = &params["settings"]["snapZones"];
        } else if (params.contains("snapZones") && params["snapZones"].is_object()) {
            submittedSnapZones = &params["snapZones"];
        }
        const bool snapLayoutsSubmitted =
            submittedSnapZones != nullptr && submittedSnapZones->contains("layouts") &&
            (*submittedSnapZones)["layouts"].is_array();

        if (params.contains("settings") && params["settings"].is_object()) {
            deepMergeJson(m_settings, params["settings"]);
        } else {
            // 兼容直接扁平传入子段（如 { features: { snapZones: true } }）
            for (const auto& [k, v] : params.items()) {
                if (k == "enabled") continue;
                if (m_settings.contains(k) && m_settings[k].is_object() && v.is_object()) {
                    deepMergeJson(m_settings[k], v);
                }
            }
        }
        if (snapLayoutsSubmitted && m_settings.contains("snapZones") &&
            m_settings["snapZones"].is_object()) {
            normalizeLoadedSnapZonesSettings(m_settings["snapZones"]);
        }
        // 全局「相邻分区窗口间距」：仅提交 zoneGap 而未整批提交 layouts 时，
        // 同步写入全部开启间距布局的 gap，确保真实吸附与各布局预览统一按新像素值生效
        if (submittedSnapZones != nullptr && !snapLayoutsSubmitted &&
            submittedSnapZones->contains("zoneGap") &&
            (*submittedSnapZones)["zoneGap"].is_number_integer() &&
            m_settings.contains("snapZones") && m_settings["snapZones"].is_object()) {
            const int g = (*submittedSnapZones)["zoneGap"].get<int>();
            if (g >= 0 && g <= 64 && m_settings["snapZones"].contains("layouts") &&
                m_settings["snapZones"]["layouts"].is_array()) {
                for (auto& l : m_settings["snapZones"]["layouts"]) {
                    if (!l.is_object()) continue;
                    if (l.value("showSpacing", true)) {
                        l["gap"] = g;
                    }
                }
            }
        }
        if (m_settings.contains("hotkeys") && m_settings["hotkeys"].is_object() &&
            m_settings["hotkeys"].contains("openWorkspaceHub") &&
            m_settings["hotkeys"]["openWorkspaceHub"].is_string()) {
            ConfigManager::instance().set(
                "/hotkeys/" + std::string(kWindowKitHotkeyNames[13]),
                m_settings["hotkeys"]["openWorkspaceHub"].get<std::string>());
        }
        saveToConfigLocked();
        reconcileProcessStateLocked(true);
        shouldWatch = m_shouldRun.load(std::memory_order_acquire) && isProcessAliveLocked();
        stopWatch = !m_shouldRun.load(std::memory_order_acquire);
        response = buildResponseJsonLocked();
    }

    if (shouldWatch) {
        startWatchdogLocked();
    } else if (stopWatch) {
        stopWatchdog();
    }
    pushStateChangedEvents();
    response["success"] = true;
    return response;
}

bool WindowKitController::setMasterEnabled(bool enabled, std::string& error) {
    if (enabled && !isBinaryInstalled()) {
        error = "Tools3000_WindowKit.exe not found";
        return false;
    }
    auto res = updateSettings({{"enabled", enabled}});
    if (!res.value("success", false)) {
        error = res.value("error", std::string("failed to update window manager state"));
        return false;
    }
    return true;
}

nlohmann::json WindowKitController::execAction(const std::string& actionName, const nlohmann::json& arg) {
    const WPARAM code = resolveActionCode(actionName);
    if (code == 0) {
        return {{"success", false}, {"error", "unknown action"}};
    }

    LPARAM lParam = 0;
    std::string workspaceId;
    if (arg.is_number_integer()) {
        lParam = static_cast<LPARAM>(arg.get<int64_t>());
    } else if (arg.is_object()) {
        if (arg.contains("index") && arg["index"].is_number_integer()) {
            lParam = static_cast<LPARAM>(arg["index"].get<int64_t>());
        } else if (arg.contains("zoneIndex") && arg["zoneIndex"].is_number_integer()) {
            lParam = static_cast<LPARAM>(arg["zoneIndex"].get<int64_t>());
        } else if (arg.contains("durationMs") && arg["durationMs"].is_number_integer()) {
            lParam = static_cast<LPARAM>(arg["durationMs"].get<int64_t>());
        } else if (arg.contains("hwnd") && arg["hwnd"].is_number_integer()) {
            lParam = static_cast<LPARAM>(arg["hwnd"].get<int64_t>());
        }
        if (arg.contains("workspaceId") && arg["workspaceId"].is_string()) {
            workspaceId = arg["workspaceId"].get<std::string>();
        }
    }

    if (code == kWindowKitActionShowZonesPreview && lParam == 0) {
        lParam = 2500;  // 默认展示 2.5 秒分区预览蒙层
    }

    // 呼出原生工作区快捷面板前第一时间在调用现场捕捉前台窗口与文件对话框上下文
    HWND capturedPrevHwnd = nullptr;
    bool capturedIsFileDialog = false;
    std::string capturedTargetProc;
    if (code == kWindowKitActionOpenWorkspaceHub) {
        capturedPrevHwnd = GetForegroundWindow();
        if (capturedPrevHwnd && IsWindow(capturedPrevHwnd)) {
            lParam = reinterpret_cast<LPARAM>(capturedPrevHwnd);
            auto& mb = MessageBridge::instance();
            if (mb.hasHandler("dialog.inspectWindow")) {
                const auto res = mb.invokeHandler(
                    "dialog.inspectWindow",
                    {{"hwnd", reinterpret_cast<int64_t>(capturedPrevHwnd)}});
                if (res.is_object()) {
                    capturedIsFileDialog = res.value("isFileDialog", false);
                    capturedTargetProc = res.value("processName", std::string{});
                }
            } else {
                capturedIsFileDialog = isLikelyFileDialogFallback(capturedPrevHwnd);
                capturedTargetProc = WinUtils::getProcessNameFromWindow(capturedPrevHwnd);
            }
        }
    }

    bool shouldPushEvents = false;
    bool shouldStartWatchdog = false;
    bool justLaunched = false;
    {
        std::lock_guard lock(m_mutex);
        if (!m_initialized) {
            loadFromConfigLocked();
            m_initialized = true;
        }
        // 交互式预览 / 编辑器 / 工作区入口：用户显式触发时自动启用对应子能力并按需拉起 WindowKit 进程，
        // 彻底根除「总开关已开但按需待机」导致的 window kit is not running 假报错。
        auto ensureFeatureEnabledForInteractiveAction = [&](const char* featureKey) {
            if (!m_settings.contains("features") || !m_settings["features"].is_object()) {
                m_settings["features"] = nlohmann::json::object();
            }
            if (!m_masterEnabled || !m_settings["features"].value(featureKey, false)) {
                m_masterEnabled = true;
                m_settings["features"][featureKey] = true;
                saveToConfigLocked();
                m_shouldRun.store(true, std::memory_order_release);
                m_circuitBreakerTripped = false;
                syncHotkeysLocked();
                shouldPushEvents = true;
            }
        };

        if (code == kWindowKitActionOpenWorkspaceHub ||
            code == kWindowKitActionLaunchWorkspaceItem ||
            code == kWindowKitActionStartWorkspaceCapture ||
            code == kWindowKitActionLaunchWorkspace) {
            ensureFeatureEnabledForInteractiveAction("workspaces");
        } else if (code == kWindowKitActionShowZonesPreview ||
                   code == kWindowKitActionOpenLayoutEditor ||
                   code == kWindowKitActionOpenLayoutEditorDirect ||
                   code == kWindowKitActionApplyLayoutById ||
                   code == kWindowKitActionApplyLayoutHotkeyDigit) {
            ensureFeatureEnabledForInteractiveAction("snapZones");
        } else if (code == kWindowKitActionOpenQuickSwitch) {
            ensureFeatureEnabledForInteractiveAction("quickSwitch");
        } else if (code == kWindowKitActionRescueOffscreen ||
                   code == kWindowKitActionRestoreAllTray) {
            ensureFeatureEnabledForInteractiveAction("multiMonitor");
        } else if (code == kWindowKitActionPreviewBorderStyle) {
            const std::string kind = (arg.is_object() && arg.contains("kind") && arg["kind"].is_string())
                ? arg["kind"].get<std::string>()
                : std::string{};
            const char* key = (kind == "alwaysOnTop" || kind == "pin") ? "alwaysOnTop" : "focusBorder";
            ensureFeatureEnabledForInteractiveAction(key);
        }

        if (code == kWindowKitActionMinimizeToTray) {
            const bool mmEnabled = m_settings.contains("features") &&
                                   m_settings["features"].is_object() &&
                                   m_settings["features"].value("multiMonitor", false);
            const bool trayMinEnabled = !m_settings.contains("multiMonitor") ||
                                        !m_settings["multiMonitor"].is_object() ||
                                        m_settings["multiMonitor"].value("enableTrayMinimize", true);
            if (!m_masterEnabled || !mmEnabled || !trayMinEnabled) {
                return {{"success", false}, {"error", "tray_minimize_disabled"}};
            }
        }
        if (!isProcessAliveLocked()) {
            if (!isBinaryInstalled()) {
                return {{"success", false}, {"error", "window_kit_binary_missing"}};
            }
            if (m_shouldRun.load(std::memory_order_acquire)) {
                if (m_circuitBreakerTripped) {
                    m_circuitBreakerTripped = false;
                }
                justLaunched = launchManagedProcessLocked(TraceId::generate());
                if (justLaunched) {
                    shouldStartWatchdog = true;
                } else {
                    return {{"success", false}, {"error", "window_kit_launch_failed"}};
                }
            }
            if (!isProcessAliveLocked()) {
                return {{"success", false}, {"error", "window kit is not running"}};
            }
        }

        if (code == kWindowKitActionOpenLayoutEditor || code == kWindowKitActionOpenLayoutEditorDirect) {
            nlohmann::json payload = {
                {"uiLang", resolveEffectiveUiLangShort()}
            };
            if (arg.is_object()) {
                if (arg.contains("monitorId") && arg["monitorId"].is_string()) {
                    payload["monitorId"] = arg["monitorId"].get<std::string>();
                }
                if (arg.contains("desktopId") && arg["desktopId"].is_string()) {
                    payload["desktopId"] = arg["desktopId"].get<std::string>();
                }
                if (arg.contains("layoutId") && arg["layoutId"].is_string()) {
                    payload["layoutId"] = arg["layoutId"].get<std::string>();
                }
                if (arg.contains("directEditor") && arg["directEditor"].is_boolean()) {
                    payload["directEditor"] = arg["directEditor"].get<bool>();
                }
                if (arg.contains("restoreSettingsHwnd") && arg["restoreSettingsHwnd"].is_number_integer()) {
                    const auto rh = arg["restoreSettingsHwnd"].get<int64_t>();
                    payload["restoreSettingsHwnd"] = rh;
                    lParam = static_cast<LPARAM>(rh);
                    if (rh > 0x100) {
                        m_pendingEditorRestoreSettings.store(true, std::memory_order_release);
                    }
                }
            }
            WinUtils::atomicWriteFileWithFlush(resolveActionPayloadPath().wstring(), payload.dump());
        }

        if (code == kWindowKitActionStartWorkspaceCapture) {
            nlohmann::json payload = {
                {"uiLang", resolveEffectiveUiLangShort()}
            };
            if (arg.is_object()) {
                if (arg.contains("workspaceId") && arg["workspaceId"].is_string()) {
                    payload["workspaceId"] = arg["workspaceId"].get<std::string>();
                }
                if (arg.contains("restoreSettingsHwnd") && arg["restoreSettingsHwnd"].is_number_integer()) {
                    const auto rh = arg["restoreSettingsHwnd"].get<int64_t>();
                    payload["restoreSettingsHwnd"] = rh;
                    lParam = static_cast<LPARAM>(rh);
                    if (rh > 0x100) {
                        m_pendingCaptureRestoreSettings.store(true, std::memory_order_release);
                    }
                }
            }
            WinUtils::atomicWriteFileWithFlush(resolveActionPayloadPath().wstring(), payload.dump());
        }

        if (code == kWindowKitActionPreviewBorderStyle) {
            nlohmann::json payload = nlohmann::json::object();
            if (arg.is_object()) {
                const std::string kind = arg.value("kind", std::string("focus"));
                lParam = (kind == "alwaysOnTop" || kind == "pin") ? 1 : 0;
                if (arg.contains("borderColor") && arg["borderColor"].is_string()) {
                    payload["borderColor"] = arg["borderColor"].get<std::string>();
                } else if (arg.contains("color") && arg["color"].is_string()) {
                    payload["borderColor"] = arg["color"].get<std::string>();
                }
                if (arg.contains("borderWidth") && arg["borderWidth"].is_number_integer()) {
                    payload["borderWidth"] = arg["borderWidth"].get<int>();
                } else if (arg.contains("thickness") && arg["thickness"].is_number_integer()) {
                    payload["borderWidth"] = arg["thickness"].get<int>();
                } else if (arg.contains("borderThickness") && arg["borderThickness"].is_number_integer()) {
                    payload["borderWidth"] = arg["borderThickness"].get<int>();
                }
                if (arg.contains("cornerRadius") && arg["cornerRadius"].is_number_integer()) {
                    payload["cornerRadius"] = arg["cornerRadius"].get<int>();
                }
                if (arg.contains("opacity") && arg["opacity"].is_number()) {
                    payload["opacity"] = arg["opacity"].get<double>();
                }
            }
            WinUtils::atomicWriteFileWithFlush(resolveActionPayloadPath().wstring(), payload.dump());
        }

        if (code == kWindowKitActionApplyLayoutHotkeyDigit) {
            if (arg.is_object() && arg.contains("digit") && arg["digit"].is_number_integer()) {
                lParam = static_cast<LPARAM>(arg["digit"].get<int64_t>());
            }
        }

        if (code == kWindowKitActionApplyLayoutById) {
            std::string layoutId;
            if (arg.is_string()) {
                layoutId = arg.get<std::string>();
            } else if (arg.is_object() && arg.contains("layoutId") && arg["layoutId"].is_string()) {
                layoutId = arg["layoutId"].get<std::string>();
            }
            const nlohmann::json payload = {
                {"layoutId", layoutId},
                {"uiLang", resolveEffectiveUiLangShort()}
            };
            WinUtils::atomicWriteFileWithFlush(resolveActionPayloadPath().wstring(), payload.dump());
        }

        if (code == kWindowKitActionLaunchWorkspace) {
            if (workspaceId.empty() && m_settings.contains("workspaces") &&
                m_settings["workspaces"].contains("items") && m_settings["workspaces"]["items"].is_array()) {
                const auto& items = m_settings["workspaces"]["items"];
                const size_t idx = (lParam >= 0) ? static_cast<size_t>(lParam) : 0;
                if (idx < items.size() && items[idx].is_object()) {
                    workspaceId = items[idx].value("id", std::string{});
                }
            }
            if (workspaceId.empty()) {
                return {{"success", false}, {"error", "workspaceId is required"}};
            }
            // 更新该工作区的 lastLaunchedAt（Unix 秒），驱动列表页上次启动时间与排序
            if (m_settings.contains("workspaces") &&
                m_settings["workspaces"].contains("items") && m_settings["workspaces"]["items"].is_array()) {
                const auto nowSec = static_cast<uint64_t>(
                    std::chrono::duration_cast<std::chrono::seconds>(
                        std::chrono::system_clock::now().time_since_epoch()).count());
                for (auto& item : m_settings["workspaces"]["items"]) {
                    if (item.is_object() && item.value("id", std::string{}) == workspaceId) {
                        item["lastLaunchedAt"] = nowSec;
                        saveToConfigLocked();
                        shouldPushEvents = true;
                        break;
                    }
                }
            }
            const nlohmann::json payload = {{"workspaceId", workspaceId}};
            WinUtils::atomicWriteFileWithFlush(resolveActionPayloadPath().wstring(), payload.dump());
        }

        if (code == kWindowKitActionOpenWorkspaceHub) {
            const nlohmann::json payload = {
                {"prevHwnd", reinterpret_cast<int64_t>(capturedPrevHwnd)},
                {"isFileDialog", capturedIsFileDialog},
                {"targetProcessName", capturedTargetProc},
                {"uiLang", resolveEffectiveUiLangShort()}
            };
            WinUtils::atomicWriteFileWithFlush(resolveActionPayloadPath().wstring(), payload.dump());
        }

        if (code == kWindowKitActionLaunchWorkspaceItem) {
            nlohmann::json payload = nlohmann::json::object();
            if (arg.is_object()) {
                if (arg.contains("workspaceId") && arg["workspaceId"].is_string()) {
                    payload["workspaceId"] = arg["workspaceId"];
                }
                if (arg.contains("appIndex") && arg["appIndex"].is_number_integer()) {
                    payload["appIndex"] = arg["appIndex"];
                } else if (arg.contains("index") && arg["index"].is_number_integer()) {
                    payload["appIndex"] = arg["index"];
                }
                if (arg.contains("mode") && arg["mode"].is_string()) {
                    payload["mode"] = arg["mode"];
                }
                if (arg.contains("app") && arg["app"].is_object()) {
                    payload["app"] = arg["app"];
                }
            }
            WinUtils::atomicWriteFileWithFlush(resolveActionPayloadPath().wstring(), payload.dump());
        }

        const bool delivered = postControlMessageLocked(kWindowKitMsgExecAction, code, lParam, justLaunched);
        if (!delivered) {
            return {{"success", false}, {"error", "window_kit_control_not_ready"}};
        }
    }

    if (shouldStartWatchdog) {
        startWatchdogLocked();
    }
    if (shouldPushEvents) {
        pushStateChangedEvents();
    }
    return {{"success", true}, {"action", actionName}};
}

void WindowKitController::updateMutedFlagBits(uint32_t clearMask, uint32_t setMask) {
    uint32_t cur = m_mutedFlags.load(std::memory_order_acquire);
    uint32_t next = 0;
    do {
        next = (cur & ~clearMask) | setMask;
        if (next == cur) return;
    } while (!m_mutedFlags.compare_exchange_weak(
        cur, next, std::memory_order_acq_rel, std::memory_order_acquire));

    if (!m_shouldRun.load(std::memory_order_acquire)) return;
    std::lock_guard lock(m_mutex);
    if (isProcessAliveLocked()) {
        postControlMessageLocked(kWindowKitMsgSetMutedFlags, static_cast<WPARAM>(next), 0);
    }
}

void WindowKitController::syncMutedFlags(bool fullscreenMuted, bool remoteMuted) {
    updateMutedFlagBits(0x03u, (fullscreenMuted ? 0x01u : 0u) | (remoteMuted ? 0x02u : 0u));
}

void WindowKitController::setRemoteMuted(bool remoteMuted) {
    updateMutedFlagBits(0x02u, remoteMuted ? 0x02u : 0u);
}

void WindowKitController::setRecordingMuted(bool recordingMuted) {
    updateMutedFlagBits(0x04u, recordingMuted ? 0x04u : 0u);
}

uint32_t WindowKitController::getMutedFlags() const noexcept {
    return m_mutedFlags.load(std::memory_order_acquire);
}

void WindowKitController::notifyHostEnvironmentChanged() {
    if (!m_shouldRun.load(std::memory_order_acquire)) return;
    std::lock_guard lock(m_mutex);
    if (isProcessAliveLocked()) {
        const std::string traceId = TraceId::generate();
        if (writeRuntimeConfigAtomicLocked(traceId)) {
            postControlMessageLocked(kWindowKitMsgReloadConfig, 0, 0);
        }
    }
}

nlohmann::json WindowKitController::runBoundedOneShotCli(
    const std::wstring& args,
    const std::filesystem::path& outputFile,
    DWORD timeoutMs) const {
    if (!isBinaryInstalled()) {
        return {{"success", false}, {"error", "Tools3000_WindowKit.exe not found"}};
    }

    std::error_code ec;
    std::filesystem::create_directories(outputFile.parent_path(), ec);
    std::filesystem::remove(outputFile, ec);

    ensurePortableDataRootEnvironment();

    const auto exePath = resolveBinaryPath();
    std::wstring cmdLine = L"\"";
    cmdLine += exePath.wstring();
    cmdLine += L"\" ";
    cmdLine += args;

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;

    PROCESS_INFORMATION pi{};
    const BOOL ok = CreateProcessW(
        exePath.c_str(),
        cmdLine.data(),
        nullptr,
        nullptr,
        FALSE,
        CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
        nullptr,
        exePath.parent_path().c_str(),
        &si,
        &pi);
    if (!ok) {
        return {{"success", false}, {"error", "failed to spawn window kit helper"}};
    }

    WinUtils::assignProcessToCurrentJob(pi.hProcess);
    CloseHandle(pi.hThread);

    const DWORD waitRes = WaitForSingleObject(pi.hProcess, timeoutMs);
    DWORD exitCode = 1;
    if (waitRes != WAIT_OBJECT_0) {
        LOG_WARN("[WindowKit] One-shot CLI timed out after {}ms; terminating helper", timeoutMs);
        TerminateProcess(pi.hProcess, 1);
        WaitForSingleObject(pi.hProcess, 500);
        CloseHandle(pi.hProcess);
        std::filesystem::remove(outputFile, ec);
        return {{"success", false}, {"error", "helper timed out"}};
    }
    GetExitCodeProcess(pi.hProcess, &exitCode);
    CloseHandle(pi.hProcess);

    const std::string body = readFileUtf8(outputFile);
    std::filesystem::remove(outputFile, ec);
    if (exitCode != 0 || body.empty()) {
        return {{"success", false}, {"error", "helper returned no data"}};
    }

    try {
        return {{"success", true}, {"data", nlohmann::json::parse(body)}};
    } catch (const std::exception& e) {
        return {{"success", false}, {"error", std::string("invalid helper json: ") + e.what()}};
    }
}

nlohmann::json WindowKitController::getMonitorsJson() {
    // 优先使用进程内毫秒级 Win32 CCD 硬件显示器枚举（与 WindowKit 100% 同源，彻底根治并发临时文件竞态）
    nlohmann::json normalized = enumerateMonitorsInProcess();

    if (normalized.empty()) {
        const auto outFile = makeUniqueOneShotTempPath(L"wk_monitors_");
        const auto res = runBoundedOneShotCli(L"--dump-monitors \"" + outFile.wstring() + L"\"", outFile, 4000);
        if (!res.value("success", false)) {
            return res;
        }
        nlohmann::json rawMonitors = nlohmann::json::array();
        if (res["data"].is_object() && res["data"].contains("monitors") && res["data"]["monitors"].is_array()) {
            rawMonitors = res["data"]["monitors"];
        } else if (res["data"].is_array()) {
            rawMonitors = res["data"];
        }

        int idx = 1;
        for (const auto& m : rawMonitors) {
            if (!m.is_object()) continue;
            int w = m.value("width", 0);
            int h = m.value("height", 0);
            if ((w <= 0 || h <= 0) && m.contains("rect") && m["rect"].is_object()) {
                const auto& r = m["rect"];
                w = r.value("right", 0) - r.value("left", 0);
                h = r.value("bottom", 0) - r.value("top", 0);
            }
            const std::string id = m.value("id", "MONITOR-" + std::to_string(idx));
            std::string name = m.value("name", m.value("deviceName", "Display " + std::to_string(idx)));
            if (name.empty() || name.rfind("\\\\.\\", 0) == 0) {
                name = "Display " + std::to_string(idx);
            }
            normalized.push_back({
                {"id", id},
                {"deviceName", m.value("deviceName", std::string{})},
                {"name", name},
                {"width", std::max(0, w)},
                {"height", std::max(0, h)},
                {"dpi", m.value("dpi", 96)},
                {"isPrimary", m.value("isPrimary", idx == 1)}
            });
            ++idx;
        }
    }

    const auto vd = getVirtualDesktopsJson();
    return {
        {"success", true},
        {"monitors", normalized},
        {"virtualDesktops", vd.value("desktops", nlohmann::json::array())},
        {"currentDesktopId", vd.value("currentDesktopId", std::string{})}
    };
}

nlohmann::json WindowKitController::getVirtualDesktopsJson() const {
    nlohmann::json desktops = nlohmann::json::array();
    std::string currentDesktopId;

    auto readGuidValue = [](HKEY root, const wchar_t* subKey, const wchar_t* valueName) -> std::string {
        HKEY hk = nullptr;
        if (RegOpenKeyExW(root, subKey, 0, KEY_READ, &hk) != ERROR_SUCCESS) {
            return {};
        }
        DWORD type = 0;
        uint8_t buf[16]{};
        DWORD cb = sizeof(buf);
        const LONG rc = RegQueryValueExW(hk, valueName, nullptr, &type, buf, &cb);
        RegCloseKey(hk);
        if (rc == ERROR_SUCCESS && type == REG_BINARY && cb == 16) {
            return formatGuidBytesLower(buf);
        }
        return {};
    };

    // 1. 优先读 Win11 / Server 2025 根目录 CurrentVirtualDesktop
    currentDesktopId = readGuidValue(
        HKEY_CURRENT_USER,
        L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops",
        L"CurrentVirtualDesktop");

    // 2. 兼容 Win10 (1809+) / Server 2019 / Server 2022 的 SessionInfo\{SessionId}\VirtualDesktops
    if (currentDesktopId.empty()) {
        DWORD sessionId = 0;
        if (ProcessIdToSessionId(GetCurrentProcessId(), &sessionId)) {
            const std::wstring sessionKey =
                L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\SessionInfo\\" +
                std::to_wstring(sessionId) + L"\\VirtualDesktops";
            currentDesktopId = readGuidValue(HKEY_CURRENT_USER, sessionKey.c_str(), L"CurrentVirtualDesktop");
        }
    }

    HKEY hKey = nullptr;
    if (RegOpenKeyExW(
            HKEY_CURRENT_USER,
            L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops",
            0,
            KEY_READ,
            &hKey) == ERROR_SUCCESS) {
        DWORD listType = 0;
        DWORD listSize = 0;
        if (RegQueryValueExW(hKey, L"VirtualDesktopIDs", nullptr, &listType, nullptr, &listSize) == ERROR_SUCCESS &&
            listType == REG_BINARY && listSize >= 16 && listSize <= 16 * 64) {
            std::vector<uint8_t> raw(listSize);
            if (RegQueryValueExW(hKey, L"VirtualDesktopIDs", nullptr, &listType, raw.data(), &listSize) == ERROR_SUCCESS) {
                const size_t count = listSize / 16;
                for (size_t i = 0; i < count; ++i) {
                    const std::string guid = formatGuidBytesLower(raw.data() + i * 16);
                    if (guid.empty()) continue;
                    std::string customName = queryVirtualDesktopCustomName(guid);
                    if (customName.empty()) {
                        customName = "桌面 " + std::to_string(i + 1);
                    }
                    desktops.push_back({
                        {"id", guid},
                        {"name", customName},
                        {"index", static_cast<int>(i + 1)},
                        {"isCurrent", !currentDesktopId.empty() && guid == currentDesktopId}
                    });
                }
            }
        }
        RegCloseKey(hKey);
    }

    if (desktops.empty() && !currentDesktopId.empty()) {
        std::string curName = queryVirtualDesktopCustomName(currentDesktopId);
        if (curName.empty()) {
            curName = "桌面 1";
        }
        desktops.push_back({
            {"id", currentDesktopId},
            {"name", curName},
            {"index", 1},
            {"isCurrent", true}
        });
    }

    return {
        {"success", true},
        {"currentDesktopId", currentDesktopId},
        {"desktops", desktops}
    };
}

bool WindowKitController::handleLayoutEditorResult(bool saved) {
    m_pendingEditorRestoreSettings.store(false, std::memory_order_release);
    const auto resultPath = resolveEditorResultPath();
    if (!saved) {
        std::error_code ec;
        std::filesystem::remove(resultPath, ec);
        return false;
    }

    const std::string raw = readFileUtf8(resultPath);
    std::error_code ec;
    std::filesystem::remove(resultPath, ec);
    if (raw.empty()) {
        LOG_WARN("[WindowKit] Layout editor result file was empty");
        return false;
    }

    nlohmann::json payload;
    try {
        payload = nlohmann::json::parse(raw);
    } catch (const std::exception& e) {
        LOG_ERROR("[WindowKit] Failed to parse layout editor result JSON: {}", e.what());
        return false;
    }
    if (!payload.is_object() || !payload.value("saved", false)) {
        return false;
    }

    // 1. 双层共视布局管理器全量同步 (action == "hubSync")
    if (payload.value("action", std::string{}) == "hubSync") {
        {
            std::lock_guard lock(m_mutex);
            if (!m_initialized) {
                loadFromConfigLocked();
                m_initialized = true;
            }
            auto& sz = m_settings["snapZones"];
            if (!sz.is_object()) {
                sz = buildDefaultSettingsJson()["snapZones"];
            }
            if (payload.contains("layouts") && payload["layouts"].is_array()) {
                nlohmann::json uiLayouts = nlohmann::json::array();
                for (const auto& l : payload["layouts"]) {
                    auto translated = translateRustLayoutToUi(l);
                    if (translated.is_object() && !translated.value("id", std::string{}).empty()) {
                        uiLayouts.push_back(std::move(translated));
                    }
                }
                // hubSync 为布局管理器权威快照：空数组同样落盘，允许用户删除全部布局
                sz["layouts"] = std::move(uiLayouts);
            }
            if (payload.contains("monitorBindings")) {
                nlohmann::json bindingsMap = nlohmann::json::object();
                if (payload["monitorBindings"].is_array()) {
                    for (const auto& b : payload["monitorBindings"]) {
                        if (!b.is_object()) continue;
                        const std::string mid = b.value("monitorId", std::string{});
                        const std::string did = b.value("desktopId", std::string{});
                        const std::string lid = b.value("layoutId", std::string{});
                        if (mid.empty() || lid.empty()) continue;
                        const std::string key = did.empty() ? mid : (mid + "@" + did);
                        bindingsMap[key] = lid;
                    }
                } else if (payload["monitorBindings"].is_object()) {
                    bindingsMap = payload["monitorBindings"];
                }
                sz["monitorBindings"] = std::move(bindingsMap);
            }
            if (payload.contains("activeLayoutId") && payload["activeLayoutId"].is_string()) {
                sz["activeLayoutId"] = payload["activeLayoutId"];
            }
            if (payload.contains("zoneGap") && payload["zoneGap"].is_number_integer()) {
                const int g = payload["zoneGap"].get<int>();
                if (g >= 0 && g <= 64) {
                    sz["zoneGap"] = g;
                }
            }
            normalizeLoadedSnapZonesSettings(sz);

            saveToConfigLocked();
            syncHotkeysLocked();
            writeRuntimeConfigAtomicLocked(TraceId::generate());
        }

        pushStateChangedEvents();
        LOG_INFO("[WindowKit] Synced layout hub snapshot to host config");
        return true;
    }

    // 2. 传统单布局 1:1 全屏编辑器保存回写
    if (!payload.contains("layout") || !payload["layout"].is_object()) {
        return false;
    }

    const nlohmann::json uiLayout = translateRustLayoutToUi(payload["layout"]);
    const std::string layoutId = uiLayout.value("id", std::string{});
    if (layoutId.empty()) {
        return false;
    }
    const std::string monitorId = payload.value("monitorId", std::string{});
    const std::string desktopId = payload.value("desktopId", std::string{});
    const bool perDesktop = payload.value("perVirtualDesktop", false);
    const int zoneGap = payload.value("zoneGap", -1);

    {
        std::lock_guard lock(m_mutex);
        if (!m_initialized) {
            loadFromConfigLocked();
            m_initialized = true;
        }
        auto& sz = m_settings["snapZones"];
        if (!sz.is_object()) {
            sz = buildDefaultSettingsJson()["snapZones"];
        }
        if (!sz.contains("layouts") || !sz["layouts"].is_array()) {
            sz["layouts"] = buildBuiltinZoneLayouts();
        }
        bool updatedExisting = false;
        for (auto& existing : sz["layouts"]) {
            if (existing.is_object() && existing.value("id", std::string{}) == layoutId) {
                existing = uiLayout;
                updatedExisting = true;
                break;
            }
        }
        if (!updatedExisting) {
            sz["layouts"].push_back(uiLayout);
        }
        if (zoneGap >= 0 && zoneGap <= 64) {
            sz["zoneGap"] = zoneGap;
        }
        if (!sz.contains("monitorBindings") || !sz["monitorBindings"].is_object()) {
            sz["monitorBindings"] = nlohmann::json::object();
        }
        if (!monitorId.empty()) {
            const std::string bindingKey =
                (perDesktop && !desktopId.empty()) ? (monitorId + "@" + desktopId) : monitorId;
            sz["monitorBindings"][bindingKey] = layoutId;
        }
        // 保存布局后激活当前保存的布局，而不是停留在之前激活的布局
        sz["activeLayoutId"] = layoutId;

        saveToConfigLocked();
        reconcileProcessStateLocked(false);
    }

    pushStateChangedEvents();
    LOG_INFO("[WindowKit] Persisted 1:1 fullscreen layout editor result id={} monitor={} desktop={}",
             layoutId, monitorId, desktopId);
    return true;
}

bool WindowKitController::handleWorkspaceCaptureResult(bool captured) {
    m_pendingCaptureRestoreSettings.store(false, std::memory_order_release);
    const auto resultPath = resolveWorkspaceCaptureResultPath();
    auto& mb = MessageBridge::instance();
    if (!captured) {
        std::error_code ec;
        std::filesystem::remove(resultPath, ec);
        const nlohmann::json cancelEvt = {{"captured", false}};
        mb.pushEvent("windowManager.workspaceCaptured", cancelEvt);
        mb.pushEvent("windowManager:workspaceCaptured", cancelEvt);
        return false;
    }

    const std::string raw = readFileUtf8(resultPath);
    std::error_code ec;
    std::filesystem::remove(resultPath, ec);
    if (raw.empty()) {
        LOG_WARN("[WindowKit] Workspace capture result file was empty");
        const nlohmann::json emptyEvt = {{"captured", false}};
        mb.pushEvent("windowManager.workspaceCaptured", emptyEvt);
        mb.pushEvent("windowManager:workspaceCaptured", emptyEvt);
        return false;
    }

    nlohmann::json parsed;
    try {
        parsed = nlohmann::json::parse(raw);
    } catch (const std::exception& e) {
        LOG_ERROR("[WindowKit] Failed to parse workspace capture JSON: {}", e.what());
        return false;
    }

    nlohmann::json apps = nlohmann::json::array();
    const auto& rawApps = (parsed.contains("apps") && parsed["apps"].is_array())
        ? parsed["apps"]
        : (parsed.contains("windows") && parsed["windows"].is_array()
               ? parsed["windows"]
               : nlohmann::json::array());
    size_t seq = 0;
    for (const auto& w : rawApps) {
        if (!w.is_object()) continue;
        apps.push_back(normalizeWorkspaceAppForUi(w, seq++));
    }

    nlohmann::json monitors = nlohmann::json::array();
    if (parsed.contains("monitors") && parsed["monitors"].is_array()) {
        int idx = 1;
        for (const auto& m : parsed["monitors"]) {
            if (!m.is_object()) continue;
            const auto rect = m.contains("rect")
                ? normalizeRectToXywh(m["rect"])
                : (m.contains("physicalRect")
                       ? normalizeRectToXywh(m["physicalRect"])
                       : nlohmann::json{{"x", 0}, {"y", 0}, {"w", m.value("width", 1920)}, {"h", m.value("height", 1080)}});
            const auto work = m.contains("workArea")
                ? normalizeRectToXywh(m["workArea"])
                : (m.contains("workRect") ? normalizeRectToXywh(m["workRect"]) : rect);
            monitors.push_back({
                {"id", m.value("id", "MONITOR-" + std::to_string(idx))},
                {"name", m.value("name", m.value("friendlyName", "Screen " + std::to_string(idx)))},
                {"width", rect.value("w", 1920)},
                {"height", rect.value("h", 1080)},
                {"rect", rect},
                {"workArea", work},
                {"dpi", m.value("dpi", 96)},
                {"isPrimary", m.value("isPrimary", idx == 1)}
            });
            ++idx;
        }
    }

    const std::string targetWsId = parsed.value("targetWorkspaceId", std::string{});
    const std::string wsId = targetWsId.empty() ? ("ws-" + std::to_string(GetTickCount64())) : targetWsId;
    const std::string boundLayoutId = parsed.value("boundLayoutId", std::string{});
    const std::string desktopId = parsed.value("desktopId", std::string{});
    const std::string desktopName = parsed.value("desktopName", std::string{});

    // 单一事实源持久化：由 C++ 宿主原子落盘至 m_settings["workspaces"]["items"]，
    // 无论由设置中心、工作区中枢还是全局热键发起捕获，均 100% 写入配置并同步至 WindowKit 运行时！
    nlohmann::json savedWorkspace = nlohmann::json::object();
    bool updatedExisting = false;
    {
        std::lock_guard lock(m_mutex);
        if (!m_initialized) {
            loadFromConfigLocked();
            m_initialized = true;
        }
        if (!m_settings.contains("workspaces") || !m_settings["workspaces"].is_object()) {
            m_settings["workspaces"] = buildDefaultSettingsJson()["workspaces"];
        }
        auto& wsSec = m_settings["workspaces"];
        if (!wsSec.contains("items") || !wsSec["items"].is_array()) {
            wsSec["items"] = nlohmann::json::array();
        }
        auto& items = wsSec["items"];
        if (!targetWsId.empty()) {
            for (auto& existing : items) {
                if (existing.is_object() && existing.value("id", std::string{}) == targetWsId) {
                    existing["apps"] = apps;
                    if (!boundLayoutId.empty()) {
                        existing["boundLayoutId"] = boundLayoutId;
                    }
                    if (!desktopId.empty()) {
                        existing["desktopId"] = desktopId;
                    }
                    if (!desktopName.empty()) {
                        existing["desktopName"] = desktopName;
                    }
                    savedWorkspace = existing;
                    updatedExisting = true;
                    break;
                }
            }
        }
        if (!updatedExisting) {
            const std::string langTag = resolveEffectiveUiLangShort();
            const bool isZh = (langTag.rfind("zh", 0) == 0);
            const size_t nextNo = items.size() + 1;
            const std::string defaultName = isZh
                ? (std::string("\xE5\xB7\xA5\xE4\xBD\x9C\xE5\x8C\xBA #") + std::to_string(nextNo))
                : ("Workspace #" + std::to_string(nextNo));
            savedWorkspace = {
                {"id", wsId},
                {"name", defaultName},
                {"boundLayoutId", boundLayoutId},
                {"desktopId", desktopId},
                {"desktopName", desktopName},
                {"moveExistingWindows", true},
                {"unrelatedAction", "keep"},
                {"createDesktopShortcut", false},
                {"apps", apps}
            };
            items.push_back(savedWorkspace);
        }
        saveToConfigLocked();
        reconcileProcessStateLocked(false);
    }

    pushStateChangedEvents();

    const nlohmann::json eventPayload = {
        {"captured", true},
        {"persisted", true},
        {"isUpdate", updatedExisting},
        {"appCount", apps.size()},
        {"targetWorkspaceId", targetWsId},
        {"monitors", monitors},
        {"workspace", savedWorkspace}
    };
    mb.pushEvent("windowManager.workspaceCaptured", eventPayload);
    mb.pushEvent("windowManager:workspaceCaptured", eventPayload);
    LOG_INFO("[WindowKit] Persisted and delivered workspace capture snapshot (id={}, apps={}, updated={})",
             wsId, apps.size(), updatedExisting);
    return true;
}

bool WindowKitController::isAlwaysOnTopActive() const noexcept {
    try {
        std::lock_guard lock(m_mutex);
        if (!m_masterEnabled || m_circuitBreakerTripped || !m_settings.is_object()) {
            return false;
        }
        const auto it = m_settings.find("features");
        if (it == m_settings.end() || !it->is_object()) {
            return false;
        }
        return it->value("alwaysOnTop", false);
    } catch (...) {
        return false;
    }
}

bool WindowKitController::tryToggleAlwaysOnTop(HWND targetHwnd) {
    bool aotEnabled = false;
    {
        std::lock_guard lock(m_mutex);
        if (!m_initialized) {
            loadFromConfigLocked();
            m_initialized = true;
        }
        if (m_masterEnabled && !m_circuitBreakerTripped && m_settings.is_object()) {
            const auto it = m_settings.find("features");
            if (it != m_settings.end() && it->is_object()) {
                aotEnabled = it->value("alwaysOnTop", false);
            }
        }
    }
    if (!aotEnabled || !isBinaryInstalled()) {
        return false;
    }
    nlohmann::json arg = nullptr;
    if (targetHwnd && IsWindow(targetHwnd)) {
        arg = {{"hwnd", reinterpret_cast<int64_t>(targetHwnd)}};
    }
    const auto res = execAction("toggle_always_on_top", arg);
    return res.is_object() && res.value("success", false);
}

bool WindowKitController::handleAlwaysOnTopResult(int resultCode, HWND targetHwnd) const {
    std::wstring message;
    switch (resultCode) {
        case kWindowKitAlwaysOnTopResultPinned:
            message = UiI18n::trW(L"窗口已置顶", L"Window pinned on top");
            break;
        case kWindowKitAlwaysOnTopResultUnpinned:
            message = UiI18n::trW(L"已取消窗口置顶", L"Window unpinned");
            break;
        case kWindowKitAlwaysOnTopResultFailedPermission:
            message = UiI18n::trW(
                L"无法置顶该窗口（可能为管理员权限）",
                L"Cannot pin this window (requires elevation)");
            break;
        default:
            return false;
    }
    try {
        EventBus::instance().publish(ShowToastEvent{std::move(message)});
    } catch (...) {
        return false;
    }
    LOG_DEBUG("[WindowKit] AlwaysOnTop result handled: code={} hwnd=0x{:x}",
              resultCode,
              reinterpret_cast<uintptr_t>(targetHwnd));
    return true;
}

bool WindowKitController::handleQuickSwitchBoundsResult() {
    const auto boundsPath = resolveQuickSwitchBoundsPath();
    const std::string raw = readFileUtf8(boundsPath);
    std::error_code ec;
    std::filesystem::remove(boundsPath, ec);
    if (raw.empty()) {
        return false;
    }

    nlohmann::json parsed;
    try {
        parsed = nlohmann::json::parse(raw);
    } catch (const std::exception& e) {
        LOG_WARN("[WindowKit] Failed to parse quickswitch bounds JSON: {}", e.what());
        return false;
    }
    if (!parsed.is_object()) return false;

    {
        std::lock_guard lock(m_mutex);
        if (!m_initialized) {
            loadFromConfigLocked();
            m_initialized = true;
        }
        auto& qs = m_settings["quickSwitch"];
        if (!qs.is_object()) {
            qs = buildDefaultSettingsJson()["quickSwitch"];
        }
        if (parsed.contains("customWidthDip") && parsed["customWidthDip"].is_number()) {
            qs["customWidthDip"] = parsed["customWidthDip"];
        } else {
            qs.erase("customWidthDip");
        }
        if (parsed.contains("customHeightDip") && parsed["customHeightDip"].is_number()) {
            qs["customHeightDip"] = parsed["customHeightDip"];
        } else {
            qs.erase("customHeightDip");
        }
        if (parsed.contains("listWidthRatio") && parsed["listWidthRatio"].is_number()) {
            qs["listWidthRatio"] = std::clamp(parsed["listWidthRatio"].get<double>(), 0.22, 0.60);
        }
        if (parsed.contains("customMonitorId") && parsed["customMonitorId"].is_string()) {
            qs["customMonitorId"] = parsed["customMonitorId"];
        }
        if (parsed.contains("customRelRect") && parsed["customRelRect"].is_object()) {
            qs["customRelRect"] = parsed["customRelRect"];
        } else {
            qs.erase("customRelRect");
        }
        saveToConfigLocked();
        writeRuntimeConfigAtomicLocked(TraceId::generate());
    }
    LOG_DEBUG("[WindowKit] Persisted Quick Switch v2 custom bounds silently");
    return true;
}

bool WindowKitController::handleWorkspaceDialogJumpResult() {
    const auto jumpPath = resolveWorkspaceDialogJumpPath();
    const std::string raw = readFileUtf8(jumpPath);
    std::error_code ec;
    std::filesystem::remove(jumpPath, ec);
    if (raw.empty()) {
        return false;
    }

    nlohmann::json parsed;
    try {
        parsed = nlohmann::json::parse(raw);
    } catch (const std::exception& e) {
        LOG_WARN("[WindowKit] Failed to parse workspace dialog jump JSON: {}", e.what());
        return false;
    }
    if (!parsed.is_object()) return false;

    const int64_t hwndVal = parsed.value("hwnd", int64_t{0});
    const std::string folderPath = parsed.value("path", std::string{});
    if (hwndVal == 0 || folderPath.empty()) {
        return false;
    }

    auto& mb = MessageBridge::instance();
    if (!mb.hasHandler("dialog.navigateToFolder")) {
        LOG_WARN("[WindowKit] dialog.navigateToFolder handler unavailable; cannot jump file dialog");
        return false;
    }
    const auto res = mb.invokeHandler(
        "dialog.navigateToFolder",
        {{"hwnd", hwndVal}, {"path", folderPath}});
    const bool ok = res.is_object() && res.value("success", false);
    LOG_INFO("[WindowKit] Dispatched workspace hub file dialog jump path='{}' ok={}", folderPath, ok);
    return ok;
}

bool WindowKitController::syncHotkeyFromOverview(
    const std::string& registeredName,
    const std::string& shortcutStr) {
    const char* configKey = mapWindowKitHotkeyRegNameToConfigKey(registeredName);
    if (!configKey) {
        return false;
    }

    {
        std::lock_guard lock(m_mutex);
        if (!m_initialized) {
            loadFromConfigLocked();
            m_initialized = true;
        }
        if (!m_settings.contains("hotkeys") || !m_settings["hotkeys"].is_object()) {
            m_settings["hotkeys"] = buildDefaultSettingsJson()["hotkeys"];
        }
        m_settings["hotkeys"][configKey] = shortcutStr;
        m_registeredHotkeys[registeredName] = shortcutStr;
        // 严守 0 进程零占用原则：录键当下不提前拉起后台进程；待用户首次按下该热键触发
        // execAction("open_workspace_hub") 时再按需优雅激活并拉起子引擎。
        saveToConfigLocked();
    }

    pushStateChangedEvents();
    return true;
}

nlohmann::json WindowKitController::browseWorkspaceFolderJson() const {
    FileDialogRequest req;
    req.mode = FileDialogMode::PickFolder;
    req.title = trW(L"选择要加入工作区的文件夹", L"Select Folder for Workspace");
    const auto res = OutOfProcessFileDialog::show(req);
    if (!res.accepted || res.selectedPath.empty()) {
        return {{"accepted", false}};
    }

    std::filesystem::path p = res.selectedPath.lexically_normal();
    std::string pathUtf8 = WinUtils::pathToUtf8(p);
    while (pathUtf8.size() > 3 && (pathUtf8.back() == '\\' || pathUtf8.back() == '/')) {
        pathUtf8.pop_back();
    }
    std::wstring leafW = p.filename().wstring();
    if (leafW.empty()) {
        leafW = p.wstring();
    }
    const std::string displayName = WinUtils::wstringToUtf8(leafW);

    wchar_t winDir[MAX_PATH]{};
    const UINT winDirLen = GetWindowsDirectoryW(winDir, static_cast<UINT>(std::size(winDir)));
    std::filesystem::path explorerExe = (winDirLen > 0)
        ? (std::filesystem::path(winDir) / L"explorer.exe")
        : std::filesystem::path(L"explorer.exe");

    const std::string launchArg = (!pathUtf8.empty() && pathUtf8.back() == '\\')
        ? pathUtf8
        : ("\"" + pathUtf8 + "\"");

    return {
        {"accepted", true},
        {"entryKind", "folder"},
        {"projectPath", pathUtf8},
        {"appName", displayName},
        {"processName", "explorer.exe"},
        {"exePath", WinUtils::pathToUtf8(explorerExe)},
        {"args", launchArg},
        {"titleHint", displayName}
    };
}

nlohmann::json WindowKitController::browseWorkspaceExecutableJson() const {
    FileDialogRequest req;
    req.mode = FileDialogMode::OpenFile;
    req.title = trW(L"选择要加入工作区的应用程序", L"Select Application for Workspace");
    req.filters = {
        {trW(L"应用程序 (*.exe;*.lnk)", L"Applications (*.exe;*.lnk)"), L"*.exe;*.lnk"},
        {trW(L"所有文件 (*.*)", L"All Files (*.*)"), L"*.*"}
    };
    const auto res = OutOfProcessFileDialog::show(req);
    if (!res.accepted || res.selectedPath.empty()) {
        return {{"accepted", false}};
    }

    std::filesystem::path targetExe = res.selectedPath.lexically_normal();
    std::string resolvedArgs;

    // 若用户选择了桌面或开始菜单的 .lnk 快捷方式，自动经 IShellLinkW 解析真实 exe 与启动参数
    std::wstring extLower = targetExe.extension().wstring();
    for (auto& ch : extLower) ch = static_cast<wchar_t>(std::towlower(ch));
    if (extLower == L".lnk") {
        const HRESULT coHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
        const bool needUninit = SUCCEEDED(coHr);
        IShellLinkW* pLink = nullptr;
        if (SUCCEEDED(CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER,
                                       IID_IShellLinkW, reinterpret_cast<void**>(&pLink))) && pLink) {
            IPersistFile* pFile = nullptr;
            if (SUCCEEDED(pLink->QueryInterface(IID_IPersistFile, reinterpret_cast<void**>(&pFile))) && pFile) {
                if (SUCCEEDED(pFile->Load(targetExe.c_str(), STGM_READ))) {
                    wchar_t pathBuf[MAX_PATH]{};
                    wchar_t argsBuf[1024]{};
                    if (SUCCEEDED(pLink->GetPath(pathBuf, MAX_PATH, nullptr, 0)) && pathBuf[0] != L'\0') {
                        targetExe = std::filesystem::path(pathBuf).lexically_normal();
                    }
                    if (SUCCEEDED(pLink->GetArguments(argsBuf, static_cast<int>(std::size(argsBuf)))) && argsBuf[0] != L'\0') {
                        resolvedArgs = WinUtils::wstringToUtf8(argsBuf);
                    }
                }
                pFile->Release();
            }
            pLink->Release();
        }
        if (needUninit) CoUninitialize();
    }

    const std::string exeUtf8 = WinUtils::pathToUtf8(targetExe);
    const std::string processName = WinUtils::wstringToUtf8(targetExe.filename().wstring());
    std::string appName = WinUtils::wstringToUtf8(targetExe.stem().wstring());
    const std::string stemLower = toLowerAsciiCopy(appName);
    if (stemLower == "code") appName = "Visual Studio Code";
    else if (stemLower == "code - insiders") appName = "VS Code Insiders";
    else if (stemLower == "chrome") appName = "Google Chrome";
    else if (stemLower == "msedge") appName = "Microsoft Edge";
    else if (stemLower == "windowsterminal") appName = "Windows Terminal";

    return {
        {"accepted", true},
        {"entryKind", "app"},
        {"projectPath", ""},
        {"appName", appName},
        {"processName", processName},
        {"exePath", exeUtf8},
        {"args", resolvedArgs},
        {"titleHint", appName}
    };
}

nlohmann::json WindowKitController::startWorkspaceCapture(const nlohmann::json& params) {
    return execAction("start_workspace_capture", params);
}

nlohmann::json WindowKitController::createWorkspaceShortcutJson(
    const std::string& workspaceId,
    const std::string& name) {
    if (workspaceId.empty()) {
        return {{"success", false}, {"error", "workspaceId is required"}};
    }

    std::string resolvedName = name;
    {
        std::lock_guard lock(m_mutex);
        if (resolvedName.empty() && m_settings.contains("workspaces") &&
            m_settings["workspaces"].contains("items") && m_settings["workspaces"]["items"].is_array()) {
            for (const auto& item : m_settings["workspaces"]["items"]) {
                if (item.is_object() && item.value("id", std::string{}) == workspaceId) {
                    resolvedName = item.value("name", std::string{});
                    break;
                }
            }
        }
    }
    if (resolvedName.empty()) {
        resolvedName = workspaceId;
    }

    PWSTR desktopPathRaw = nullptr;
    if (FAILED(SHGetKnownFolderPath(FOLDERID_Desktop, 0, nullptr, &desktopPathRaw)) || !desktopPathRaw) {
        return {{"success", false}, {"error", "failed to resolve user Desktop folder"}};
    }
    std::filesystem::path desktopDir(desktopPathRaw);
    CoTaskMemFree(desktopPathRaw);

    const std::string safeName = sanitizeShortcutFileName(resolvedName);
    const std::filesystem::path lnkPath = desktopDir / (WinUtils::utf8ToWstring(safeName) + L".lnk");
    const std::filesystem::path exePath = WinUtils::getExePath();
    if (exePath.empty()) {
        return {{"success", false}, {"error", "failed to resolve host executable path"}};
    }

    const HRESULT coHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    const bool needUninit = SUCCEEDED(coHr);

    IShellLinkW* pLink = nullptr;
    HRESULT hr = CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_IShellLinkW,
                                  reinterpret_cast<void**>(&pLink));
    if (FAILED(hr) || !pLink) {
        if (needUninit) CoUninitialize();
        return {{"success", false}, {"error", "failed to create IShellLinkW COM object"}};
    }

    const std::wstring wId = WinUtils::utf8ToWstring(workspaceId);
    const std::wstring wArgs = L"--launch-workspace \"" + wId + L"\"";
    const std::wstring wDesc = L"Tools3000 Workspace: " + WinUtils::utf8ToWstring(resolvedName);

    pLink->SetPath(exePath.c_str());
    pLink->SetArguments(wArgs.c_str());
    pLink->SetWorkingDirectory(exePath.parent_path().c_str());
    pLink->SetIconLocation(exePath.c_str(), 0);
    pLink->SetDescription(wDesc.c_str());

    IPersistFile* pFile = nullptr;
    hr = pLink->QueryInterface(IID_IPersistFile, reinterpret_cast<void**>(&pFile));
    if (SUCCEEDED(hr) && pFile) {
        hr = pFile->Save(lnkPath.c_str(), TRUE);
        pFile->Release();
    }
    pLink->Release();
    if (needUninit) CoUninitialize();

    if (FAILED(hr)) {
        return {{"success", false}, {"error", "failed to save desktop shortcut .lnk file"}};
    }

    LOG_INFO("[WindowKit] Created desktop workspace shortcut: {} (id={})",
             WinUtils::pathToUtf8(lnkPath), workspaceId);
    return {
        {"success", true},
        {"shortcutPath", WinUtils::pathToUtf8(lnkPath)}
    };
}

nlohmann::json WindowKitController::auditBindingsJson() {
    std::unordered_set<std::string> liveMonitors;
    bool hasHardwareMonitorId = false;
    const auto monRes = getMonitorsJson();
    if (monRes.value("success", false) && monRes.contains("monitors") && monRes["monitors"].is_array()) {
        for (const auto& m : monRes["monitors"]) {
            if (m.is_object()) {
                const std::string id = toLowerAsciiCopy(m.value("id", std::string{}));
                if (!id.empty()) {
                    if (isHardwareMonitorId(id)) {
                        hasHardwareMonitorId = true;
                    }
                    liveMonitors.insert(id);
                }
                const std::string devName = toLowerAsciiCopy(m.value("deviceName", std::string{}));
                if (!devName.empty()) {
                    liveMonitors.insert(devName);
                }
            }
        }
    }

    std::unordered_set<std::string> liveDesktops;
    const auto vdRes = getVirtualDesktopsJson();
    if (vdRes.contains("desktops") && vdRes["desktops"].is_array()) {
        for (const auto& d : vdRes["desktops"]) {
            if (d.is_object()) {
                const std::string id = d.value("id", std::string{});
                if (!id.empty()) liveDesktops.insert(toLowerAsciiCopy(id));
            }
        }
    }

    nlohmann::json offlineMonitors = nlohmann::json::array();
    nlohmann::json removedDesktops = nlohmann::json::array();
    size_t totalBindings = 0;

    {
        std::lock_guard lock(m_mutex);
        if (!m_initialized) {
            loadFromConfigLocked();
            m_initialized = true;
        }
        if (m_settings.contains("snapZones") && m_settings["snapZones"].is_object() &&
            m_settings["snapZones"].contains("monitorBindings") &&
            m_settings["snapZones"]["monitorBindings"].is_object()) {
            for (const auto& [rawKey, val] : m_settings["snapZones"]["monitorBindings"].items()) {
                if (!val.is_string()) continue;
                ++totalBindings;
                std::string monId = rawKey;
                std::string deskId;
                const auto atPos = rawKey.rfind('@');
                if (atPos != std::string::npos && atPos > 0 && atPos + 1 < rawKey.size()) {
                    monId = rawKey.substr(0, atPos);
                    deskId = rawKey.substr(atPos + 1);
                }
                const std::string lowerMonId = toLowerAsciiCopy(monId);
                // Fail-Closed 护栏：若当前会话（如精简 RDP）无法读到 CCD 硬件 ID，绝不将合法硬件 PnP 绑定误判为离线显示器
                const bool hardwareAuditUnavailable =
                    isHardwareMonitorId(lowerMonId) && !hasHardwareMonitorId;
                if (!liveMonitors.empty() &&
                    !hardwareAuditUnavailable &&
                    !liveMonitors.contains(lowerMonId)) {
                    offlineMonitors.push_back({
                        {"key", rawKey},
                        {"monitorId", monId},
                        {"desktopId", deskId},
                        {"layoutId", val.get<std::string>()}
                    });
                }
                if (!deskId.empty() && !liveDesktops.empty() &&
                    !liveDesktops.contains(toLowerAsciiCopy(deskId))) {
                    removedDesktops.push_back({
                        {"key", rawKey},
                        {"monitorId", monId},
                        {"desktopId", deskId},
                        {"layoutId", val.get<std::string>()}
                    });
                }
            }
        }
    }

    return {
        {"success", true},
        {"totalBindings", totalBindings},
        {"offlineMonitorCount", offlineMonitors.size()},
        {"removedDesktopCount", removedDesktops.size()},
        {"offlineMonitorBindings", offlineMonitors},
        {"removedDesktopBindings", removedDesktops}
    };
}

nlohmann::json WindowKitController::cleanStaleBindingsJson(
    bool cleanOfflineMonitors,
    bool cleanRemovedDesktops) {
    const auto audit = auditBindingsJson();
    if (!audit.value("success", false)) {
        return audit;
    }

    std::unordered_set<std::string> keysToRemove;
    if (cleanOfflineMonitors && audit.contains("offlineMonitorBindings")) {
        for (const auto& item : audit["offlineMonitorBindings"]) {
            if (item.is_object() && item.contains("key")) {
                keysToRemove.insert(item["key"].get<std::string>());
            }
        }
    }
    if (cleanRemovedDesktops && audit.contains("removedDesktopBindings")) {
        for (const auto& item : audit["removedDesktopBindings"]) {
            if (item.is_object() && item.contains("key")) {
                keysToRemove.insert(item["key"].get<std::string>());
            }
        }
    }

    size_t removedCount = 0;
    if (!keysToRemove.empty()) {
        std::lock_guard lock(m_mutex);
        if (m_settings.contains("snapZones") && m_settings["snapZones"].is_object() &&
            m_settings["snapZones"].contains("monitorBindings") &&
            m_settings["snapZones"]["monitorBindings"].is_object()) {
            auto& bindings = m_settings["snapZones"]["monitorBindings"];
            for (const auto& k : keysToRemove) {
                if (bindings.contains(k)) {
                    bindings.erase(k);
                    ++removedCount;
                }
            }
            if (removedCount > 0) {
                saveToConfigLocked();
                reconcileProcessStateLocked(false);
            }
        }
    }

    if (removedCount > 0) {
        pushStateChangedEvents();
        LOG_INFO("[WindowKit] Cleaned {} stale monitor/desktop layout binding(s)", removedCount);
    }
    return {
        {"success", true},
        {"removedCount", removedCount}
    };
}

nlohmann::json WindowKitController::previewBorderStyle(const nlohmann::json& params) {
    return execAction("preview_border_style", params);
}

nlohmann::json WindowKitController::launchWorkspaceById(const std::string& workspaceId) {
    if (workspaceId.empty()) {
        return {{"success", false}, {"error", "workspaceId is required"}};
    }
    // 允许从桌面快捷方式冷启动已保存的工作区：若当前未启子进程，确保 master & workspaces 有效后拉起
    {
        std::lock_guard lock(m_mutex);
        if (!m_initialized) {
            loadFromConfigLocked();
            m_initialized = true;
        }
        if (!m_masterEnabled || !m_settings["features"].value("workspaces", false)) {
            m_masterEnabled = true;
            m_settings["features"]["workspaces"] = true;
            saveToConfigLocked();
            reconcileProcessStateLocked(true);
        }
    }
    return execAction("launch_workspace", {{"workspaceId", workspaceId}});
}

nlohmann::json WindowKitController::captureWorkspaceJson(const std::string& name) {
    const auto outFile = makeUniqueOneShotTempPath(L"wk_capture_");
    std::filesystem::path cfgPath;
    {
        std::lock_guard lock(m_mutex);
        if (!m_initialized) {
            loadFromConfigLocked();
            m_initialized = true;
        }
        if (writeRuntimeConfigAtomicLocked(TraceId::generate())) {
            cfgPath = resolveRuntimeConfigPath();
        }
    }
    std::wstring cliArgs = L"--capture-workspace \"" + outFile.wstring() + L"\"";
    if (!cfgPath.empty()) {
        cliArgs += L" --config \"" + cfgPath.wstring() + L"\"";
    }
    const auto res = runBoundedOneShotCli(cliArgs, outFile, 4500);
    if (!res.value("success", false)) {
        return res;
    }
    nlohmann::json apps = nlohmann::json::array();
    const auto& data = res["data"];
    const auto& rawApps = (data.is_object() && data.contains("apps") && data["apps"].is_array())
        ? data["apps"]
        : (data.is_object() && data.contains("windows") && data["windows"].is_array()
               ? data["windows"]
               : nlohmann::json::array());
    size_t seq = 0;
    for (const auto& w : rawApps) {
        if (!w.is_object()) continue;
        apps.push_back(normalizeWorkspaceAppForUi(w, seq++));
    }

    const std::string wsId = "ws-" + std::to_string(GetTickCount64());
    const std::string wsName = name.empty() ? ("Workspace " + std::to_string(GetTickCount64() % 1000)) : name;
    return {
        {"success", true},
        {"monitors", data.is_object() ? data.value("monitors", nlohmann::json::array()) : nlohmann::json::array()},
        {"workspace", {
            {"id", wsId},
            {"name", wsName},
            {"boundLayoutId", data.is_object() ? data.value("boundLayoutId", std::string{}) : std::string{}},
            {"desktopId", data.is_object() ? data.value("desktopId", std::string{}) : std::string{}},
            {"desktopName", data.is_object() ? data.value("desktopName", std::string{}) : std::string{}},
            {"moveExistingWindows", true},
            {"unrelatedAction", "keep"},
            {"createDesktopShortcut", false},
            {"apps", apps}
        }}
    };
}

nlohmann::json WindowKitController::importPowerToysLayoutsJson(const std::string& sourcePath) {
    const auto outFile = makeUniqueOneShotTempPath(L"wk_pt_import_");
    std::wstring args = L"--import-powertoys \"" + outFile.wstring() + L"\"";
    if (!sourcePath.empty()) {
        args += L" --source \"";
        args += WinUtils::utf8ToWstring(sourcePath);
        args += L"\"";
    }
    const auto res = runBoundedOneShotCli(args, outFile, 4500);
    if (!res.value("success", false)) {
        return res;
    }

    nlohmann::json uiLayouts = nlohmann::json::array();
    if (res["data"].is_object() && res["data"].contains("layouts") && res["data"]["layouts"].is_array()) {
        for (const auto& l : res["data"]["layouts"]) {
            uiLayouts.push_back(translateRustLayoutToUi(l));
        }
    }
    return {
        {"success", true},
        {"importedCount", uiLayouts.size()},
        {"layouts", uiLayouts}
    };
}

nlohmann::json WindowKitController::getRuntimeStatsJson() const {
    std::lock_guard lock(m_mutex);
    return buildRuntimeStatsLocked();
}

nlohmann::json WindowKitController::listSearchableWorkspacesJson() const {
    std::lock_guard lock(m_mutex);
    if (!m_masterEnabled ||
        !m_settings.contains("features") ||
        !m_settings["features"].value("workspaces", false)) {
        return nlohmann::json::array();
    }
    if (!m_settings.contains("workspaces") ||
        !m_settings["workspaces"].is_object() ||
        !m_settings["workspaces"].contains("items") ||
        !m_settings["workspaces"]["items"].is_array()) {
        return nlohmann::json::array();
    }
    return m_settings["workspaces"]["items"];
}

void WindowKitController::pushStateChangedEvents() const {
    auto& mb = MessageBridge::instance();
    const auto response = getSettingsJson();
    mb.pushEvent("windowManager:stateChanged", response);
    mb.pushEvent("plugins:changed", {
        {"id", "window_manager"},
        {"enabled", response.value("enabled", false)}
    });
    mb.pushEvent("hotkeys:changed", {
        {"source", "window_manager"},
        {"enabled", response.value("enabled", false)}
    });
}

}  // namespace tools3000::core
