// ─────────────────────────────────────────────────────────────────────────────
// MessageBridge.cpp — 原生 GPUI 宿主 <-> C++ IPC 桥接层实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/ipc/MessageBridge.h"
#include "core/ipc/WindowKitController.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/SystemInteractionHandlers.h"
#include "core/ipc/AutoStartPolicy.h"
#include "core/logger/Logger.h"
#include "core/plugin/PluginManager.h"
#include "core/utils/TraceId.h"
#include "core/config/ConfigManager.h"
#include "core/config/TrayClickPolicy.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/MouseHook.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/WinUtils.h"
#include "core/utils/ScreenWindowPicker.h"
#include "core/utils/FileManagerLauncher.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/QuickLookSelectionProvider.h"
#include "core/utils/FileLocksmithEngine.h"
#include "core/stats/StatsManager.h"
#include "core/stats/PerformanceMonitor.h"
#include "core/update/UpdateChecker.h"
#include "core/backup/ConfigBackupService.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/remote/RemoteMasterEngine.h"
#include "core/utils/UiThreadJoin.h"
#include "core/Tools3000Version.h"
#include <algorithm>
#include <array>
#include <atomic>
#include <cctype>
#include <chrono>
#include <cstddef>
#include <cwchar>
#include <condition_variable>
#include <deque>
#include <filesystem>
#include <fstream>
#include <list>
#include <map>
#include <memory>
#include <mutex>
#include <optional>
#include <string_view>
#include <thread>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>
#include <shobjidl.h>
#include <shellapi.h>
#include <tlhelp32.h>
#include <wincodec.h>
#include <wrl/client.h>

#pragma comment(lib, "windowscodecs.lib")

namespace {

using json = nlohmann::json;
constexpr size_t MaxBridgeMessageBytes = 1024 * 1024;
constexpr size_t MaxFeedbackBridgeMessageBytes = 36 * 1024 * 1024;

size_t resolveBridgeMessageSizeLimit(std::string_view messageJson) noexcept {
    const std::string_view head = messageJson.substr(0, (messageJson.size() < 512u) ? messageJson.size() : 512u);
    const size_t keyPos = head.find("\"method\"");
    if (keyPos != std::string_view::npos) {
        size_t pos = keyPos + 8;
        while (pos < head.size() && (head[pos] == ' ' || head[pos] == '\t' || head[pos] == '\r' || head[pos] == '\n')) ++pos;
        if (pos < head.size() && head[pos] == ':') {
            ++pos;
            while (pos < head.size() && (head[pos] == ' ' || head[pos] == '\t' || head[pos] == '\r' || head[pos] == '\n')) ++pos;
            if (pos < head.size() && head[pos] == '"') {
                ++pos;
                const size_t endQuote = head.find('"', pos);
                if (endQuote != std::string_view::npos) {
                    const std::string_view method = head.substr(pos, endQuote - pos);
                    if (method == "feedback.submit" || method == "feedback.preview" ||
                        method == "i18n.exportLanguagePack" || method == "i18n.importLanguagePack") {
                        return MaxFeedbackBridgeMessageBytes;
                    }
                }
            }
        }
    }
    return MaxBridgeMessageBytes;
}

int extractFallbackRequestId(std::string_view messageJson) noexcept {
    const std::string_view head = messageJson.substr(0, (messageJson.size() < 512u) ? messageJson.size() : 512u);
    const size_t keyPos = head.find("\"id\"");
    if (keyPos == std::string_view::npos) return 0;
    size_t pos = keyPos + 4;
    while (pos < head.size() && (head[pos] == ' ' || head[pos] == '\t' || head[pos] == '\r' || head[pos] == '\n')) ++pos;
    if (pos >= head.size() || head[pos] != ':') return 0;
    ++pos;
    while (pos < head.size() && (head[pos] == ' ' || head[pos] == '\t' || head[pos] == '\r' || head[pos] == '\n')) ++pos;
    long long val = 0;
    bool hasDigit = false;
    while (pos < head.size() && head[pos] >= '0' && head[pos] <= '9') {
        hasDigit = true;
        val = val * 10 + (head[pos] - '0');
        if (val > 2147483647LL) return 0;
        ++pos;
    }
    return hasDigit ? static_cast<int>(val) : 0;
}

std::string bridgeErrorResponse(int id, int code, std::string_view message) {
    return json{{"id", id}, {"error", {{"code", code}, {"message", std::string(message)}}}}
        .dump(-1, ' ', false, json::error_handler_t::replace);
}

std::string bridgeRawSuccessResponse(int id, std::string_view rawResultJson) {
    std::string trimmed = std::string(rawResultJson);
    while (!trimmed.empty() && static_cast<unsigned char>(trimmed.front()) <= 0x20) {
        trimmed.erase(trimmed.begin());
    }
    while (!trimmed.empty() && static_cast<unsigned char>(trimmed.back()) <= 0x20) {
        trimmed.pop_back();
    }
    if (trimmed.empty()) {
        trimmed = "null";
    }
    std::string out;
    out.reserve(24 + trimmed.size());
    out.append("{\"id\":");
    out.append(std::to_string(id));
    out.append(",\"result\":");
    out.append(trimmed);
    out.push_back('}');
    return out;
}

// 零堆分配顶层 JSON-RPC 头部扫描器：在 UI 主线程极速提取顶层整数 "id" 与无转义字符串 "method"，
// 彻底消除异步 IPC 在主线程与工作线程的双重全量 json::parse 开销；任何非常规/转义/畸形文本均安全回退慢路径。
bool tryFastExtractJsonRpcHeader(std::string_view text, int& outId, std::string& outMethod) noexcept {
    auto skipWs = [&](size_t& pos) noexcept {
        while (pos < text.size()) {
            const char c = text[pos];
            if (c != ' ' && c != '\t' && c != '\r' && c != '\n') break;
            ++pos;
        }
    };

    auto skipString = [&](size_t& pos, std::string_view* plainSlice, bool& hadEscape) noexcept -> bool {
        if (pos >= text.size() || text[pos] != '"') return false;
        ++pos;
        const size_t start = pos;
        hadEscape = false;
        while (pos < text.size()) {
            const unsigned char c = static_cast<unsigned char>(text[pos]);
            if (c < 0x20) return false; // JSON 字符串内禁止裸控制字符
            if (c == '\\') {
                hadEscape = true;
                ++pos;
                if (pos >= text.size()) return false;
                const char esc = text[pos];
                if (esc == 'u') {
                    if (pos + 4 >= text.size()) return false;
                    for (size_t k = 1; k <= 4; ++k) {
                        const char hc = text[pos + k];
                        const bool isHex = (hc >= '0' && hc <= '9') ||
                                           (hc >= 'a' && hc <= 'f') ||
                                           (hc >= 'A' && hc <= 'F');
                        if (!isHex) return false;
                    }
                    pos += 5;
                    continue;
                }
                if (esc != '"' && esc != '\\' && esc != '/' && esc != 'b' &&
                    esc != 'f' && esc != 'n' && esc != 'r' && esc != 't') {
                    return false;
                }
                ++pos;
                continue;
            }
            if (c == '"') {
                if (plainSlice) *plainSlice = text.substr(start, pos - start);
                ++pos;
                return true;
            }
            ++pos;
        }
        return false;
    };

    size_t pos = 0;
    skipWs(pos);
    if (pos >= text.size() || text[pos] != '{') return false;
    ++pos;

    int parsedId = 0;
    bool foundMethod = false;
    std::string_view methodView;
    int depth = 1;

    // 顶层键值对循环（depth == 1）
    for (;;) {
        skipWs(pos);
        if (pos >= text.size()) return false;
        if (text[pos] == '}') {
            ++pos;
            --depth;
            break;
        }
        std::string_view keyView;
        bool keyEsc = false;
        if (!skipString(pos, &keyView, keyEsc)) return false;
        skipWs(pos);
        if (pos >= text.size() || text[pos] != ':') return false;
        ++pos;
        skipWs(pos);
        if (pos >= text.size()) return false;

        if (!keyEsc && keyView == "id") {
            bool neg = false;
            if (text[pos] == '-') {
                neg = true;
                ++pos;
            }
            if (pos >= text.size() || text[pos] < '0' || text[pos] > '9') return false;
            long long val = 0;
            while (pos < text.size() && text[pos] >= '0' && text[pos] <= '9') {
                val = val * 10 + (text[pos] - '0');
                if (val > 2147483647LL) return false;
                ++pos;
            }
            // 若紧跟小数点或指数，交给完整解析器处理
            if (pos < text.size() && (text[pos] == '.' || text[pos] == 'e' || text[pos] == 'E')) {
                return false;
            }
            parsedId = static_cast<int>(neg ? -val : val);
        } else if (!keyEsc && keyView == "method") {
            bool valEsc = false;
            std::string_view mSlice;
            if (!skipString(pos, &mSlice, valEsc) || valEsc) return false;
            methodView = mSlice;
            foundMethod = true;
        } else {
            // 跳过任意合法 JSON value（嵌套对象/数组/字符串/字面量/数字）
            const char vc = text[pos];
            if (vc == '"') {
                bool dummyEsc = false;
                if (!skipString(pos, nullptr, dummyEsc)) return false;
            } else if (vc == '{' || vc == '[') {
                std::vector<char> stack;
                stack.reserve(8);
                stack.push_back(vc == '{' ? '}' : ']');
                ++pos;
                while (!stack.empty()) {
                    if (pos >= text.size()) return false;
                    const char nc = text[pos];
                    if (nc == '"') {
                        bool dummyEsc = false;
                        if (!skipString(pos, nullptr, dummyEsc)) return false;
                        continue;
                    }
                    if (nc == '{') {
                        stack.push_back('}');
                    } else if (nc == '[') {
                        stack.push_back(']');
                    } else if (nc == '}' || nc == ']') {
                        if (stack.back() != nc) return false;
                        stack.pop_back();
                    }
                    ++pos;
                }
            } else {
                // 数字、true、false、null
                const size_t litStart = pos;
                while (pos < text.size()) {
                    const char lc = text[pos];
                    if (lc == ',' || lc == '}' || lc == ' ' || lc == '\t' || lc == '\r' || lc == '\n') break;
                    if (lc == '"' || lc == '{' || lc == '[' || lc == ']') return false;
                    ++pos;
                }
                if (pos == litStart) return false;
            }
        }

        skipWs(pos);
        if (pos >= text.size()) return false;
        if (text[pos] == ',') {
            ++pos;
            continue;
        }
        if (text[pos] == '}') {
            ++pos;
            --depth;
            break;
        }
        return false;
    }

    skipWs(pos);
    if (depth != 0 || pos != text.size() || !foundMethod) return false;
    outId = parsedId;
    outMethod.assign(methodView.data(), methodView.size());
    return true;
}

std::optional<std::filesystem::path> choosePath(bool save, bool folder = false) {
    const bool isZh = tools3000::core::isUiLanguageChinese();
    tools3000::core::FileDialogRequest req{};
    req.ownerHwnd = nullptr;
    if (folder) {
        req.mode = tools3000::core::FileDialogMode::PickFolder;
        req.title = tools3000::core::trWCstrFor(isZh, L"选择保存目录", L"Select Save Directory");
    } else {
        req.mode = save ? tools3000::core::FileDialogMode::SaveFile : tools3000::core::FileDialogMode::OpenFile;
        req.filters = {
            {tools3000::core::trWCstrFor(isZh, L"Tools3000 配置 (*.json)", L"Tools3000 Configuration (*.json)"), L"*.json"},
            {tools3000::core::trWCstrFor(isZh, L"所有文件 (*.*)", L"All Files (*.*)"), L"*.*"},
        };
        req.defaultExtension = L"json";
        if (save) {
            req.defaultFileName = L"Tools3000-config.json";
        }
        req.title = save
            ? tools3000::core::trWCstrFor(isZh, L"导出 Tools3000 配置", L"Export Tools3000 Configuration")
            : tools3000::core::trWCstrFor(isZh, L"导入 Tools3000 配置", L"Import Tools3000 Configuration");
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

// A path selected by the native picker carries an explicit user gesture and is
// allowed outside AppData. A path supplied directly by WebView IPC does not;
// constrain that untrusted route to the application's config directory.
bool isApprovedDirectConfigPath(const std::filesystem::path& input, bool importing) {
    if (input.empty() || !input.is_absolute() ||
        tools3000::core::WinUtils::toLower(input.extension().wstring()) != L".json" ||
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

bool isApprovedDirectLangPackExportPath(const std::filesystem::path& input) {
    if (input.empty() || !input.is_absolute() ||
        tools3000::core::WinUtils::toLower(input.extension().wstring()) != L".json" ||
        std::any_of(input.begin(), input.end(), [](const auto& component) {
            return component == L"..";
        })) {
        return false;
    }

    std::error_code ec;
    const auto parent = std::filesystem::canonical(input.parent_path(), ec);
    if (ec || parent.empty()) return false;
    const auto resolved = (parent / input.filename()).lexically_normal();

    const std::array<std::filesystem::path, 3> allowedRoots = {
        tools3000::core::UiI18n::getCustomLanguagePackDirectory(),
        tools3000::core::WinUtils::getAppDataDirectory(),
        std::filesystem::temp_directory_path(ec),
    };
    for (const auto& root : allowedRoots) {
        if (root.empty()) continue;
        std::error_code rootEc;
        const auto canonRoot = std::filesystem::weakly_canonical(root, rootEc);
        if (!rootEc && !canonRoot.empty() && isPathWithin(resolved, canonRoot)) {
            return true;
        }
    }
    return false;
}

bool isSafeCustomLangPackInputFile(const std::filesystem::path& input, uint64_t& outSize) {
    outSize = 0;
    if (input.empty() || !input.is_absolute() ||
        tools3000::core::WinUtils::toLower(input.extension().wstring()) != L".json" ||
        std::any_of(input.begin(), input.end(), [](const auto& component) {
            return component == L"..";
        })) {
        return false;
    }
    WIN32_FILE_ATTRIBUTE_DATA fad{};
    if (!GetFileAttributesExW(input.c_str(), GetFileExInfoStandard, &fad)) {
        return false;
    }
    if ((fad.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0 ||
        (fad.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
        return false;
    }
    ULARGE_INTEGER sz{};
    sz.LowPart = fad.nFileSizeLow;
    sz.HighPart = fad.nFileSizeHigh;
    outSize = sz.QuadPart;
    return outSize > 0 && outSize <= tools3000::core::UiI18n::kMaxCustomLanguagePackBytes;
}

std::optional<std::filesystem::path> chooseCustomLanguagePackPath(bool save, const std::string& defaultTag) {
    tools3000::core::FileDialogRequest req{};
    req.ownerHwnd = nullptr;
    req.mode = save ? tools3000::core::FileDialogMode::SaveFile
                    : tools3000::core::FileDialogMode::OpenFile;
    if (save) {
        req.title = tools3000::core::UiI18n::trW(
            L"导出 Tools3000 语言包",
            L"Export Tools3000 Language Pack");
        req.filters = {
            {tools3000::core::UiI18n::trW(
                L"Tools3000 语言包 (*.t3klang.json)",
                L"Tools3000 Language Pack (*.t3klang.json)"), L"*.t3klang.json"},
            {tools3000::core::UiI18n::trW(
                L"JSON 文件 (*.json)",
                L"JSON Files (*.json)"), L"*.json"},
            {tools3000::core::UiI18n::trW(
                L"所有文件 (*.*)",
                L"All Files (*.*)"), L"*.*"},
        };
        req.defaultExtension = L"t3klang.json";
        const std::string safeTag = tools3000::core::UiI18n::isValidCustomPackId(defaultTag)
            ? defaultTag
            : std::string("en-US");
        req.defaultFileName = tools3000::core::WinUtils::utf8ToWstring(
            "tools3000-lang-" + safeTag + ".t3klang.json");
    } else {
        req.title = tools3000::core::UiI18n::trW(
            L"导入 Tools3000 语言包",
            L"Import Tools3000 Language Pack");
        req.filters = {
            {tools3000::core::UiI18n::trW(
                L"Tools3000 语言包 (*.t3klang.json;*.json)",
                L"Tools3000 Language Pack (*.t3klang.json;*.json)"), L"*.t3klang.json;*.json"},
            {tools3000::core::UiI18n::trW(
                L"所有文件 (*.*)",
                L"All Files (*.*)"), L"*.*"},
        };
        req.defaultExtension = L"json";
    }
    const auto res = tools3000::core::OutOfProcessFileDialog::show(req);
    if (!res.accepted || res.selectedPath.empty()) {
        return std::nullopt;
    }
    return res.selectedPath;
}

json customPackMetaToJson(const tools3000::core::CustomLanguagePackMeta& meta) {
    return {
        {"id", meta.id},
        {"name", meta.name},
        {"nativeName", meta.nativeName},
        {"dir", meta.dir},
        {"baseLocale", meta.baseLocale},
        {"appVersion", meta.appVersion},
        {"author", meta.author},
    };
}

json customPackSummaryToJson(const tools3000::core::CustomLanguagePackSummary& pack,
                             const std::string& activePackId) {
    const std::string lowerId = tools3000::core::WinUtils::toLower(pack.meta.id);
    const std::string lowerActive = tools3000::core::WinUtils::toLower(activePackId);
    const bool isActive = !activePackId.empty() && lowerId == lowerActive;
    const std::string fileName = tools3000::core::WinUtils::pathToUtf8(
        tools3000::core::WinUtils::utf8ToPath(pack.filePath).filename());
    return {
        {"id", pack.meta.id},
        {"name", pack.meta.name},
        {"nativeName", pack.meta.nativeName},
        {"dir", pack.meta.dir},
        {"baseLocale", pack.meta.baseLocale},
        {"appVersion", pack.meta.appVersion},
        {"author", pack.meta.author},
        {"meta", customPackMetaToJson(pack.meta)},
        {"fileName", fileName},
        {"filePath", pack.filePath},
        {"uiCount", pack.uiEntryCount},
        {"nativeCount", pack.nativeEntryCount},
        {"uiEntryCount", pack.uiEntryCount},
        {"nativeEntryCount", pack.nativeEntryCount},
        {"isOfficialOverride", pack.isOfficialOverride},
        {"officialTag", pack.officialTag},
        {"fileSizeBytes", pack.fileSizeBytes},
        {"modifiedUnix", pack.modifiedUnix},
        {"active", isActive},
    };
}

void mergeNonEmptyUiOverrides(json& baseObj, const json& overlayObj, const std::string& prefix = "", int depth = 0) {
    if (depth > 16 || !baseObj.is_object() || !overlayObj.is_object()) return;
    for (auto it = overlayObj.begin(); it != overlayObj.end(); ++it) {
        const std::string fullKey = prefix.empty() ? it.key() : (prefix + "." + it.key());
        if (it.value().is_string()) {
            const std::string& val = it.value().get_ref<const std::string&>();
            if (!val.empty()) {
                baseObj[fullKey] = val;
            }
        } else if (it.value().is_object()) {
            mergeNonEmptyUiOverrides(baseObj, it.value(), fullKey, depth + 1);
        }
    }
}

std::size_t countUiEntriesInJson(const json& node, int depth = 0) noexcept {
    if (depth > 16 || !node.is_object()) return 0;
    std::size_t count = 0;
    for (auto it = node.begin(); it != node.end(); ++it) {
        if (it.value().is_object()) {
            count += countUiEntriesInJson(it.value(), depth + 1);
        } else if (it.value().is_string() && !it.value().get_ref<const std::string&>().empty()) {
            ++count;
        }
    }
    return count;
}

void broadcastAppearanceChangedEvent(bool notifyWindowKit = true) {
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
        {"fontFamily", config.get<std::string>("/general/fontFamily", "auto")}
    });
}

bool setAutoStart(bool enabled);

namespace {

constexpr wchar_t AUTOSTART_TASK_NAME[] = L"Tools3000_Autostart";

bool executeSilentCommand(const std::wstring& cmd, std::string* capturedOutput = nullptr) {
    constexpr std::size_t MaxCapturedOutputBytes = 1024u * 1024u;
    STARTUPINFOEXW startupInfo{};
    STARTUPINFOW& si = startupInfo.StartupInfo;
    si.cb = sizeof(STARTUPINFOW);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;

    HANDLE readPipe = nullptr;
    HANDLE writePipe = nullptr;
    if (capturedOutput) {
        SECURITY_ATTRIBUTES pipeSecurity{sizeof(SECURITY_ATTRIBUTES), nullptr, TRUE};
        if (!CreatePipe(&readPipe, &writePipe, &pipeSecurity, 0) ||
            !SetHandleInformation(readPipe, HANDLE_FLAG_INHERIT, 0)) {
            if (readPipe) CloseHandle(readPipe);
            if (writePipe) CloseHandle(writePipe);
            return false;
        }
        si.dwFlags |= STARTF_USESTDHANDLES;
        si.hStdOutput = writePipe;
        si.hStdError = writePipe;
        si.hStdInput = nullptr;
    }

    PROCESS_INFORMATION pi{};
    std::wstring cmdBuffer = cmd;

    std::vector<unsigned char> attributeStorage;
    if (capturedOutput) {
        SIZE_T attributeBytes = 0;
        InitializeProcThreadAttributeList(nullptr, 1, 0, &attributeBytes);
        if (attributeBytes == 0) {
            CloseHandle(readPipe);
            CloseHandle(writePipe);
            return false;
        }
        attributeStorage.resize(attributeBytes);
        startupInfo.lpAttributeList = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(
            attributeStorage.data());
        if (!InitializeProcThreadAttributeList(
                startupInfo.lpAttributeList, 1, 0, &attributeBytes)) {
            CloseHandle(readPipe);
            CloseHandle(writePipe);
            return false;
        }

        // bInheritHandles must remain TRUE for STARTF_USESTDHANDLES, but the
        // attribute list turns inheritance into an explicit allow-list.
        HANDLE inheritedHandles[] = {writePipe};
        if (!UpdateProcThreadAttribute(
                startupInfo.lpAttributeList, 0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                inheritedHandles, sizeof(inheritedHandles), nullptr, nullptr)) {
            DeleteProcThreadAttributeList(startupInfo.lpAttributeList);
            startupInfo.lpAttributeList = nullptr;
            CloseHandle(readPipe);
            CloseHandle(writePipe);
            return false;
        }
        si.cb = sizeof(STARTUPINFOEXW);
    }

    BOOL ok = CreateProcessW(
        nullptr,
        cmdBuffer.data(),
        nullptr,
        nullptr,
        capturedOutput != nullptr,
        CREATE_NO_WINDOW | (capturedOutput ? EXTENDED_STARTUPINFO_PRESENT : 0),
        nullptr,
        nullptr,
        reinterpret_cast<LPSTARTUPINFOW>(&startupInfo),
        &pi
    );

    if (startupInfo.lpAttributeList) {
        DeleteProcThreadAttributeList(startupInfo.lpAttributeList);
        startupInfo.lpAttributeList = nullptr;
    }

    if (!ok) {
        if (readPipe) CloseHandle(readPipe);
        if (writePipe) CloseHandle(writePipe);
        return false;
    }

    CloseHandle(pi.hThread);
    pi.hThread = nullptr;

    if (writePipe) {
        CloseHandle(writePipe);
        writePipe = nullptr;
    }

    bool timedOut = false;
    bool outputTooLarge = false;
    bool pipeFailed = false;
    if (capturedOutput) {
        capturedOutput->clear();
        char buffer[4096];
        const auto appendOutput = [&](const char* data, DWORD bytes) {
            if (capturedOutput->size() + bytes > MaxCapturedOutputBytes) {
                outputTooLarge = true;
                return false;
            }
            capturedOutput->append(data, bytes);
            return true;
        };
        const ULONGLONG deadline = GetTickCount64() + 3000;
        for (;;) {
            DWORD available = 0;
            if (!PeekNamedPipe(readPipe, nullptr, 0, nullptr, &available, nullptr)) {
                DWORD currentExitCode = STILL_ACTIVE;
                if (!GetExitCodeProcess(pi.hProcess, &currentExitCode) || currentExitCode == STILL_ACTIVE) {
                    pipeFailed = true;
                    TerminateProcess(pi.hProcess, ERROR_BROKEN_PIPE);
                    WaitForSingleObject(pi.hProcess, 1000);
                }
                break;
            }
            while (available > 0) {
                DWORD bytesRead = 0;
                const DWORD requested = std::min<DWORD>(available, sizeof(buffer));
                if (!ReadFile(readPipe, buffer, requested, &bytesRead, nullptr) || bytesRead == 0) break;
                if (!appendOutput(buffer, bytesRead)) {
                    TerminateProcess(pi.hProcess, ERROR_BUFFER_OVERFLOW);
                    WaitForSingleObject(pi.hProcess, 1000);
                    break;
                }
                available -= bytesRead;
            }

            if (outputTooLarge) break;

            const ULONGLONG now = GetTickCount64();
            if (now >= deadline) {
                timedOut = true;
                TerminateProcess(pi.hProcess, ERROR_TIMEOUT);
                WaitForSingleObject(pi.hProcess, 1000);
                break;
            }
            const DWORD waitMs = static_cast<DWORD>((std::min)(
                deadline - now, static_cast<ULONGLONG>(50)));
            const DWORD processWait = WaitForSingleObject(pi.hProcess, waitMs);
            if (processWait == WAIT_OBJECT_0) break;
            if (processWait == WAIT_FAILED) {
                pipeFailed = true;
                TerminateProcess(pi.hProcess, GetLastError());
                WaitForSingleObject(pi.hProcess, 1000);
                break;
            }
        }

        if (!outputTooLarge) {
            // Drain only bytes already buffered. A blocking ReadFile can hang
            // forever if a descendant process retained the pipe handle.
            for (;;) {
                DWORD available = 0;
                if (!PeekNamedPipe(readPipe, nullptr, 0, nullptr, &available, nullptr) || available == 0) break;
                DWORD bytesRead = 0;
                const DWORD requested = (std::min)(available, static_cast<DWORD>(sizeof(buffer)));
                if (!ReadFile(readPipe, buffer, requested, &bytesRead, nullptr) || bytesRead == 0) break;
                if (!appendOutput(buffer, bytesRead)) break;
            }
        }
        CloseHandle(readPipe);
    }

    const DWORD waitResult = WaitForSingleObject(pi.hProcess, 3000);
    if (waitResult == WAIT_TIMEOUT) {
        timedOut = true;
        TerminateProcess(pi.hProcess, ERROR_TIMEOUT);
        WaitForSingleObject(pi.hProcess, 1000);
    }
    DWORD exitCode = 1;
    GetExitCodeProcess(pi.hProcess, &exitCode);
    CloseHandle(pi.hProcess);
    return !timedOut && !outputTooLarge && !pipeFailed && exitCode == 0;
}

std::optional<std::filesystem::path> currentExecutablePath() {
    wchar_t exePath[32768]{};
    const DWORD length = GetModuleFileNameW(
        nullptr, exePath, static_cast<DWORD>(std::size(exePath)));
    if (length == 0 || length >= std::size(exePath)) return std::nullopt;
    return std::filesystem::path(std::wstring(exePath, length));
}

std::wstring decodeCapturedProcessText(const std::string& raw) {
    if (raw.empty()) return {};
    if (raw.size() >= 2 &&
        static_cast<unsigned char>(raw[0]) == 0xFF &&
        static_cast<unsigned char>(raw[1]) == 0xFE) {
        const size_t wcharCount = (raw.size() - 2) / sizeof(wchar_t);
        std::wstring wide(wcharCount, L'\0');
        if (wcharCount > 0) {
            std::memcpy(wide.data(), raw.data() + 2, wcharCount * sizeof(wchar_t));
        }
        while (!wide.empty() && wide.back() == L'\0') {
            wide.pop_back();
        }
        return wide;
    }
    std::string_view slice(raw);
    if (slice.size() >= 3 &&
        static_cast<unsigned char>(slice[0]) == 0xEF &&
        static_cast<unsigned char>(slice[1]) == 0xBB &&
        static_cast<unsigned char>(slice[2]) == 0xBF) {
        slice.remove_prefix(3);
    }
    if (slice.empty()) return {};
    const int utf8Len = MultiByteToWideChar(
        CP_UTF8, MB_ERR_INVALID_CHARS, slice.data(), static_cast<int>(slice.size()), nullptr, 0);
    if (utf8Len > 0) {
        std::wstring wide(static_cast<size_t>(utf8Len), L'\0');
        MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, slice.data(),
                            static_cast<int>(slice.size()), wide.data(), utf8Len);
        return wide;
    }
    const int acpLen = MultiByteToWideChar(
        CP_ACP, 0, slice.data(), static_cast<int>(slice.size()), nullptr, 0);
    if (acpLen > 0) {
        std::wstring wide(static_cast<size_t>(acpLen), L'\0');
        MultiByteToWideChar(CP_ACP, 0, slice.data(),
                            static_cast<int>(slice.size()), wide.data(), acpLen);
        return wide;
    }
    return {};
}

std::optional<std::wstring> queryAutoStartTaskXml() {
    std::string output;
    // 优先查询当前用户隔离的任务计划 (Tools3000\Autorun for <User>)
    std::wstring taskName = tools3000::core::autostart::getAutoStartTaskName();
    std::wstring queryCmd = L"schtasks.exe /query /tn \"" + taskName + L"\" /xml";
    if (executeSilentCommand(queryCmd, &output) && !output.empty()) {
        std::wstring decoded = decodeCapturedProcessText(output);
        if (!decoded.empty()) {
            return decoded;
        }
    }

    return std::nullopt;
}

bool removeRegistryAutoStart() {
    if (tools3000::core::autostart::isTestMode()) {
        return true;
    }
    constexpr wchar_t keyPath[] = L"Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    HKEY key = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, keyPath, 0, KEY_SET_VALUE, &key) == ERROR_SUCCESS) {
        RegDeleteValueW(key, L"Tools3000");
        RegCloseKey(key);
    }
    return true;
}

bool setRegistryAutoStart(bool enabled) {
    if (tools3000::core::autostart::isTestMode()) {
        return true;
    }
    constexpr wchar_t keyPath[] = L"Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    HKEY key = nullptr;
    if (RegCreateKeyExW(HKEY_CURRENT_USER, keyPath, 0, nullptr, 0, KEY_SET_VALUE,
                        nullptr, &key, nullptr) != ERROR_SUCCESS) {
        return false;
    }

    LSTATUS status = ERROR_SUCCESS;
    if (enabled) {
        wchar_t exePath[32768]{};
        DWORD length = GetModuleFileNameW(nullptr, exePath, static_cast<DWORD>(std::size(exePath)));
        if (length == 0 || length >= std::size(exePath)) {
            RegCloseKey(key);
            return false;
        }
        std::wstring command = L"\"" + std::wstring(exePath, length) + L"\" --silent";
        status = RegSetValueExW(key, L"Tools3000", 0, REG_SZ,
                                reinterpret_cast<const BYTE*>(command.c_str()),
                                static_cast<DWORD>((command.size() + 1) * sizeof(wchar_t)));
    } else {
        status = RegDeleteValueW(key, L"Tools3000");
        if (status == ERROR_FILE_NOT_FOUND) status = ERROR_SUCCESS;
    }
    RegCloseKey(key);
    return status == ERROR_SUCCESS;
}

bool isAutoStartEnabled() {
    // 0. 测试模式全局熔断：避免单测产生对 Task Scheduler 或物理注册表的探测副作用
    if (tools3000::core::autostart::isTestMode()) {
        return tools3000::core::ConfigManager::instance().get<bool>("/general/autoStart", false);
    }

    const auto executable = currentExecutablePath();

    // 1. 计划任务检查
    if (executable) {
        tools3000::core::autostart::migrateLegacyTasksCOM(executable->wstring());
    }

    // 2. 原生 COM 接口精准检查
    if (executable && tools3000::core::autostart::isTaskRegisteredCOM(executable->wstring())) {
        return true;
    }

    // 3. 开发环境防篡改守卫：若当前为非生产二进制且系统存在已配置好的正式安装版，保持生效
    if (executable && tools3000::core::autostart::isNonProductionBinary(*executable)) {
        if (const auto prodExe = tools3000::core::autostart::getInstalledProductionExecutable()) {
            if (tools3000::core::autostart::isTaskRegisteredCOM(prodExe->wstring())) {
                return true;
            }
        }
    }

    // 4. 查询计划任务 XML 内容校验（纯只读探测，绝不在只读状态查询中暗中触发 UAC 写操作）
    if (const auto taskXml = queryAutoStartTaskXml()) {
        if (executable && tools3000::core::autostart::taskTargetsExecutable(*taskXml, *executable)) {
            return true;
        }
        if (executable && tools3000::core::autostart::isNonProductionBinary(*executable)) {
            if (const auto prodExe = tools3000::core::autostart::getInstalledProductionExecutable()) {
                if (tools3000::core::autostart::taskTargetsExecutable(*taskXml, *prodExe)) {
                    return true;
                }
            }
            return false;
        }
        LOG_WARN("AutoStart task points to a different executable path; reporting disabled for current binary.");
    }

    // 5. 兜底查询注册表 Run 键 (Tools3000)
    constexpr wchar_t keyPath[] = L"Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    HKEY key = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, keyPath, 0, KEY_QUERY_VALUE, &key) == ERROR_SUCCESS) {
        DWORD type = 0;
        LSTATUS status = RegQueryValueExW(key, L"Tools3000", nullptr, &type, nullptr, nullptr);
        RegCloseKey(key);
        if (status == ERROR_SUCCESS) return true;
    }
    return false;
}

// ── 开机自启状态原子缓存（启动预热 + 后台快读 <1µs） ─────────────────────
std::atomic<bool> s_autoStartCached{false};
std::atomic<bool> s_autoStartCacheValid{false};
std::mutex s_autoStartMutex;

bool isAutoStartEnabled();

bool getCachedAutoStart(bool forceRefresh = false) {
    if (!forceRefresh && s_autoStartCacheValid.load(std::memory_order_acquire)) {
        return s_autoStartCached.load(std::memory_order_relaxed);
    }
    std::lock_guard<std::mutex> lock(s_autoStartMutex);
    if (!forceRefresh && s_autoStartCacheValid.load(std::memory_order_relaxed)) {
        return s_autoStartCached.load(std::memory_order_relaxed);
    }
    const bool enabled = isAutoStartEnabled();
    s_autoStartCached.store(enabled, std::memory_order_relaxed);
    s_autoStartCacheValid.store(true, std::memory_order_release);
    return enabled;
}

void updateAutoStartCache(bool enabled) {
    s_autoStartCached.store(enabled, std::memory_order_relaxed);
    s_autoStartCacheValid.store(true, std::memory_order_release);
}

} // namespace

bool setAutoStartImpl(bool enabled) {
    if (tools3000::core::autostart::isTestMode()) {
        LOG_INFO("AutoStart change skipped because test mode (TOOLS3000_TEST_MODE) is active.");
        return true;
    }

    const auto executable = currentExecutablePath();
    if (!executable) {
        return setRegistryAutoStart(enabled);
    }

    const std::wstring exeStr = executable->wstring();
    const std::wstring exeDir = executable->parent_path().wstring();
    const std::wstring userTaskName = tools3000::core::autostart::getFullTaskPath();

    if (enabled) {
        removeRegistryAutoStart();

        // 1. 如果已是管理员，直接原生 COM API 注册
        if (tools3000::core::WinUtils::isCurrentProcessElevated()) {
            if (tools3000::core::autostart::registerTaskCOM(exeStr)) {
                LOG_INFO("AutoStart Task Scheduler task '{}' created via native TaskScheduler COM API.",
                         tools3000::core::WinUtils::wstringToUtf8(userTaskName));
                return true;
            }
        } else {
            // 2. 如果是普通权限，通过 ShellExecuteEx 请求提权执行 --register-autostart
            SHELLEXECUTEINFOW sei = {sizeof(sei)};
            sei.fMask = SEE_MASK_NOCLOSEPROCESS;
            sei.lpVerb = L"runas";
            sei.lpFile = exeStr.c_str();
            sei.lpParameters = L"--register-autostart";
            sei.lpDirectory = exeDir.c_str();
            sei.nShow = SW_HIDE;
            if (ShellExecuteExW(&sei)) {
                if (sei.hProcess) {
                    WaitForSingleObject(sei.hProcess, 5000);
                    DWORD exitCode = 1;
                    GetExitCodeProcess(sei.hProcess, &exitCode);
                    CloseHandle(sei.hProcess);
                    if (exitCode == 0) {
                        LOG_INFO("AutoStart Task Scheduler task '{}' registered via elevated helper.",
                                 tools3000::core::WinUtils::wstringToUtf8(userTaskName));
                        return true;
                    }
                }
            }
        }

        // 3. 兜底方案：注册表 HKCU Run 键
        LOG_WARN("Task Scheduler autostart failed/denied, falling back to Registry Run key.");
        return setRegistryAutoStart(true);
    } else {
        bool taskCleared = true;
        const bool hasScheduledTask =
            tools3000::core::autostart::isTaskRegisteredCOM(exeStr) ||
            queryAutoStartTaskXml().has_value();
        if (hasScheduledTask) {
            if (tools3000::core::WinUtils::isCurrentProcessElevated()) {
                taskCleared = tools3000::core::autostart::unregisterTaskCOM();
            } else if (!tools3000::core::autostart::unregisterTaskCOM()) {
                taskCleared = false;
                SHELLEXECUTEINFOW sei = {sizeof(sei)};
                sei.fMask = SEE_MASK_NOCLOSEPROCESS;
                sei.lpVerb = L"runas";
                sei.lpFile = exeStr.c_str();
                sei.lpParameters = L"--unregister-autostart";
                sei.lpDirectory = exeDir.c_str();
                sei.nShow = SW_HIDE;
                if (ShellExecuteExW(&sei) && sei.hProcess) {
                    if (WaitForSingleObject(sei.hProcess, 5000) == WAIT_OBJECT_0) {
                        DWORD exitCode = 1;
                        if (GetExitCodeProcess(sei.hProcess, &exitCode) && exitCode == 0) {
                            taskCleared = true;
                        }
                    }
                    CloseHandle(sei.hProcess);
                }
            }
        }
        removeRegistryAutoStart();
        if (!taskCleared) {
            LOG_WARN("AutoStart Task Scheduler entry could not be removed (elevation denied or failed).");
            return false;
        }
        LOG_INFO("AutoStart disabled idempotently (Task Scheduler and Registry entries cleared).");
        return true;
    }
}

bool setAutoStart(bool enabled) {
    const bool ok = setAutoStartImpl(enabled);
    if (ok) {
        updateAutoStartCache(enabled);
    }
    return ok;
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

void syncRuntimeSettingsFromConfig(const char* source) {
    auto& config = tools3000::core::ConfigManager::instance();
    const bool desiredAutoStart = config.get<bool>("/general/autoStart", false);
    setAutoStart(desiredAutoStart);

    const std::string language = config.get<std::string>("/general/language", "auto");
    tools3000::core::UiI18n::setConfiguredLanguage(language);
    tools3000::core::Logger::setLanguage(language);
    applyLogLevel(config.get<std::string>("/general/logLevel", tools3000::core::Logger::kDefaultLogLevel));
    tools3000::core::Logger::setRetentionDays(config.get<uint32_t>("/general/logRetentionDays", 7));

    tools3000::core::KeyboardHook::instance().syncConfigCache();

    auto& hotkeyMgr = tools3000::core::HotkeyManager::instance();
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

    const std::string theme = config.get<std::string>("/general/theme", "system");
    const std::string accentColor = config.get<std::string>("/general/accentColor", "blue");
    const std::string surfaceMaterial = config.get<std::string>("/general/surfaceMaterial", "mica");
    const std::string trayIconTheme = config.get<std::string>("/general/trayIconTheme", "system");
    const std::string fontFamily = config.get<std::string>("/general/fontFamily", "auto");

    tools3000::core::WinUtils::applyNativeMenuTheme(theme);
    tools3000::core::EventBus::instance().publish(tools3000::core::ThemeChangedEvent{
        theme,
        accentColor,
        trayIconTheme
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
        {"fontFamily", fontFamily}
    });
    tools3000::core::MessageBridge::instance().pushEvent("config:changed", {
        {"source", source}
    });
}

std::atomic<bool> g_hasQuarantinedHandlers{false};

}  // namespace

namespace tools3000::core {

MessageBridge& MessageBridge::instance() {
    static MessageBridge inst;
    return inst;
}

void MessageBridge::registerHandlerImpl(const std::string& method,
                                        MessageHandler handler,
                                        bool isHostOwned) {
    auto slot = std::make_shared<HandlerSlot>();
    slot->handler = std::move(handler);
    slot->isHostOwned = isHostOwned;
    std::shared_ptr<HandlerSlot> replaced;
    {
        std::unique_lock lock(m_mutex);
        if (auto it = m_handlers.find(method); it != m_handlers.end()) {
            replaced = std::move(it->second);
            it->second = std::move(slot);
        } else {
            m_handlers.emplace(method, std::move(slot));
        }
    }
    if (replaced) retireSlots({std::move(replaced)});
    LOG_TRACE("注册 IPC 处理器: method={}", method);
}

void MessageBridge::registerHandler(const std::string& method, MessageHandler handler) {
    registerHandlerImpl(method, std::move(handler), false);
}

void MessageBridge::registerAsyncHandler(const std::string& method, MessageHandler handler) {
    markMethodAsync(method);
    registerHandlerImpl(method, std::move(handler), false);
}

void MessageBridge::registerHostHandler(const std::string& method, MessageHandler handler) {
    registerHandlerImpl(method, std::move(handler), true);
}

void MessageBridge::registerAsyncHostHandler(const std::string& method, MessageHandler handler) {
    markMethodAsync(method);
    registerHandlerImpl(method, std::move(handler), true);
}

void MessageBridge::registerRawHandlerImpl(const std::string& method,
                                           RawMessageHandler handler,
                                           bool isHostOwned) {
    auto slot = std::make_shared<HandlerSlot>();
    slot->rawHandler = std::move(handler);
    slot->isHostOwned = isHostOwned;
    std::shared_ptr<HandlerSlot> replaced;
    {
        std::unique_lock lock(m_mutex);
        if (auto it = m_handlers.find(method); it != m_handlers.end()) {
            replaced = std::move(it->second);
            it->second = std::move(slot);
        } else {
            m_handlers.emplace(method, std::move(slot));
        }
    }
    if (replaced) retireSlots({std::move(replaced)});
    LOG_TRACE("注册 IPC 处理器: method={}", method);
}

void MessageBridge::registerRawHandler(const std::string& method, RawMessageHandler handler) {
    registerRawHandlerImpl(method, std::move(handler), false);
}

void MessageBridge::registerAsyncRawHandler(const std::string& method, RawMessageHandler handler) {
    markMethodAsync(method);
    registerRawHandlerImpl(method, std::move(handler), false);
}

void MessageBridge::registerRawHostHandler(const std::string& method, RawMessageHandler handler) {
    registerRawHandlerImpl(method, std::move(handler), true);
}

void MessageBridge::registerAsyncRawHostHandler(const std::string& method, RawMessageHandler handler) {
    markMethodAsync(method);
    registerRawHandlerImpl(method, std::move(handler), true);
}

bool MessageBridge::hasQuarantinedHandlers() const noexcept {
    return g_hasQuarantinedHandlers.load(std::memory_order_acquire);
}

void MessageBridge::retireSlots(std::vector<std::shared_ptr<HandlerSlot>> slots,
                                bool boundedForShutdown) {
    // Intentionally leaked only for pathological handlers that are still
    // executing during process shutdown. Destroying their std::function (or a
    // plugin DLL) while its code is on another thread would be a UAF.
    static auto* quarantinedMutex = new std::mutex();
    static auto* quarantinedSlots = new std::vector<std::shared_ptr<HandlerSlot>>();
    for (const auto& slot : slots) {
        std::unique_lock lock(slot->mutex);
        slot->accepting = false;
        if (boundedForShutdown &&
            !slot->idle.wait_for(lock, std::chrono::seconds(2),
                                 [&slot]() { return slot->activeCalls == 0; })) {
            LOG_CRITICAL("IPC handler 在关闭期限内未返回，已隔离保留以避免卸载 UAF: activeCalls={}",
                         slot->activeCalls);
            g_hasQuarantinedHandlers.store(true, std::memory_order_release);
            lock.unlock();
            std::lock_guard quarantineLock(*quarantinedMutex);
            quarantinedSlots->push_back(slot);
            continue;
        }
        if (!boundedForShutdown) {
            slot->idle.wait(lock, [&slot]() { return slot->activeCalls == 0; });
        }
        slot->handler = nullptr;
        slot->rawHandler = nullptr;
    }
}

void MessageBridge::unregisterHandler(const std::string& method) {
    std::shared_ptr<HandlerSlot> removed;
    {
        std::unique_lock lock(m_mutex);
        if (const auto it = m_handlers.find(method); it != m_handlers.end()) {
            removed = std::move(it->second);
            m_handlers.erase(it);
        }
    }
    if (removed) retireSlots({std::move(removed)}, true);
}

size_t MessageBridge::unregisterHandlersByPrefix(const std::string& prefix) {
    std::vector<std::shared_ptr<HandlerSlot>> removed;
    {
        std::unique_lock lock(m_mutex);
        for (auto it = m_handlers.begin(); it != m_handlers.end();) {
            if (it->first.starts_with(prefix) && !it->second->isHostOwned) {
                removed.push_back(std::move(it->second));
                it = m_handlers.erase(it);
            } else {
                ++it;
            }
        }
    }
    const size_t count = removed.size();
    retireSlots(std::move(removed), true);
    if (count > 0) LOG_DEBUG("注销 IPC 命名空间: prefix={}, count={}", prefix, count);
    return count;
}

std::string MessageBridge::handleMessage(const std::string& messageJson) {
    TraceId::Scope scope;
    int id = 0;
    const size_t maxBytes = resolveBridgeMessageSizeLimit(messageJson);
    if (messageJson.size() > maxBytes) {
        id = extractFallbackRequestId(messageJson);
        LOG_WARN("拒绝过大的 IPC 消息: {} bytes", messageJson.size());
        return bridgeErrorResponse(id, -32600, "Request exceeds size limit");
    }
    try {
        auto request = json::parse(messageJson);
        id = request.value("id", 0);
        std::string method = request.value("method", "");
        json params = (request.contains("params") && !request["params"].is_null()) ? request["params"] : json::object();

        LOG_DEBUG("收到前端消息: id={}, method={}", id, method);

        std::shared_ptr<HandlerSlot> slot;
        {
            std::shared_lock lock(m_mutex);
            auto it = m_handlers.find(method);
            if (it != m_handlers.end()) slot = it->second;
        }
        bool acquired = false;
        bool useRawHandler = false;
        if (slot) {
            std::lock_guard lock(slot->mutex);
            if (slot->accepting && (slot->handler || slot->rawHandler)) {
                ++slot->activeCalls;
                acquired = true;
                useRawHandler = static_cast<bool>(slot->rawHandler);
            }
        }
        if (!acquired) {
            LOG_WARN("未知的 IPC 方法: {}", method);
            json response = {
                {"id", id},
                {"error", {{"code", -32601}, {"message", "Method not found: " + method}}}
            };
            return response.dump();
        }

        const auto start = std::chrono::steady_clock::now();
        if (useRawHandler) {
            std::string rawResult;
            try {
                rawResult = slot->rawHandler(params);
            } catch (...) {
                std::lock_guard lock(slot->mutex);
                if (--slot->activeCalls == 0) slot->idle.notify_all();
                throw;
            }
            {
                std::lock_guard lock(slot->mutex);
                if (--slot->activeCalls == 0) slot->idle.notify_all();
            }
            const auto elapsedUs = std::chrono::duration_cast<std::chrono::microseconds>(
                std::chrono::steady_clock::now() - start).count();
            LOG_DEBUG("IPC 响应完成: method={}, id={}, 耗时={}us", method, id, elapsedUs);
            return bridgeRawSuccessResponse(id, rawResult);
        }

        json result;
        try {
            result = slot->handler(params);
        } catch (...) {
            std::lock_guard lock(slot->mutex);
            if (--slot->activeCalls == 0) slot->idle.notify_all();
            throw;
        }
        {
            std::lock_guard lock(slot->mutex);
            if (--slot->activeCalls == 0) slot->idle.notify_all();
        }
        const auto elapsedUs = std::chrono::duration_cast<std::chrono::microseconds>(
            std::chrono::steady_clock::now() - start).count();
        LOG_DEBUG("IPC 响应完成: method={}, id={}, 耗时={}us", method, id, elapsedUs);

        if (result.is_object() && result.size() == 1 && result.contains("__raw_json_result") &&
            result["__raw_json_result"].is_string()) {
            return bridgeRawSuccessResponse(
                id, result["__raw_json_result"].get_ref<const std::string&>());
        }

        json response = {
            {"id", id},
            {"result", result}
        };
        return response.dump(-1, ' ', false, json::error_handler_t::replace);
    } catch (const std::exception& e) {
        LOG_ERROR("IPC 处理器异常: id={}, error={}", id, e.what());
        json response = {
            {"id", id},
            {"error", {{"code", -32603}, {"message", std::string("Internal error: ") + e.what()}}}
        };
        return response.dump(-1, ' ', false, json::error_handler_t::replace);
    } catch (...) {
        LOG_ERROR("IPC 处理器未知异常: id={}", id);
        json response = {
            {"id", id},
            {"error", {{"code", -32603}, {"message", "Internal error: unknown exception"}}}
        };
        return response.dump(-1, ' ', false, json::error_handler_t::replace);
    }
}

// ── 异步方法线程池 ──────────────────────────────────────────────────────────
//
// 队列里只保存原始消息文本和响应回调，处理器是任务真正执行时才从 m_handlers
// 查找的。因此排队中的任务不会持有插件 DLL 内的 std::function，插件卸载不会
// 留下指向已卸载模块的悬空调用。

namespace {

// 8 线程异步池：避免慢速内容搜索与批量扩展属性提取占满槽位而饿死文件 OCR / 图标 / 设置等高频前台 IPC。
constexpr size_t AsyncWorkerCount = 8;

/// 队列上限。搜索场景下堆积几乎都来自连续击键，因此过载时丢弃最旧的一条，
/// 并立刻给它回一个错误响应，避免前端 Promise 悬挂到超时。
constexpr size_t MaxQueuedAsyncJobs = 64;
constexpr auto DefaultAsyncJobTimeout = std::chrono::seconds(30);
// 全文搜索会真实读取并解压大量文档。前端已经为 search.query 保留 30 分钟，
// 后端不能再用普通 IPC 的 30 秒熔断提前返回空结果。
constexpr auto SearchQueryAsyncJobTimeout = std::chrono::minutes(30);
// 弹出模态文件对话框或 UAC 提权确认框的异步方法等待用户交互，不能被 30 秒看门狗熔断。
constexpr auto InteractiveAsyncJobTimeout = std::chrono::minutes(30);

std::chrono::steady_clock::duration asyncJobTimeoutForMethod(std::string_view method) noexcept {
    if (method == "search.query") {
        return SearchQueryAsyncJobTimeout;
    }
    if (method == "config.export" ||
        method == "config.import" ||
        method == "i18n.exportLanguagePack" ||
        method == "i18n.importLanguagePack" ||
        method == "capture.browseDirectory" ||
        method == "backup.browseDirectory" ||
        method == "search.browseExcludeDirectory" ||
        method == "system.browseFileLocksmithTarget" ||
        method == "app.exportLogs" ||
        method == "capture.saveHistoryItemAs" ||
        method == "system.pickForegroundWindow" ||
        method == "autoStart.set" ||
        method == "general.updateSettings" ||
        method == "app.restartElevated" ||
        method == "app.restartDemoted" ||
        method == "search.openFileAsAdmin" ||
        method == "system.openFileAsAdmin" ||
        method == "search.openAsAdmin" ||
        method == "system.openAsAdmin") {
        return InteractiveAsyncJobTimeout;
    }
    return DefaultAsyncJobTimeout;
}

std::mutex g_workerPoolMutex;

}  // namespace

struct MessageBridge::WorkerPool {
    struct Completion {
        Completion(int requestId, AsyncResponder callback)
            : id(requestId), responder(std::move(callback)) {}

        int id = 0;
        AsyncResponder responder;
        std::atomic<bool> responded{false};
    };

    struct Job {
        std::string message;
        std::shared_ptr<Completion> completion;
        std::function<void()> internalTask;
        std::chrono::steady_clock::duration timeout = DefaultAsyncJobTimeout;
    };

    struct WorkerState {
        bool active = false;
        bool timedOut = false;
        std::chrono::steady_clock::time_point startedAt{};
        std::chrono::steady_clock::duration timeout = DefaultAsyncJobTimeout;
        std::shared_ptr<Completion> completion;
    };

    std::vector<std::thread> threads;
    std::vector<std::unique_ptr<WorkerState>> workerStates;
    std::thread watchdog;
    std::deque<Job> jobs;
    std::mutex mutex;
    std::condition_variable cv;
    std::condition_variable watchdogCv;
    bool stopping = false;
    bool circuitOpen = false;

    static void respondOnce(const std::shared_ptr<Completion>& completion,
                            std::string response,
                            const char* context) noexcept {
        if (!completion || !completion->responder ||
            completion->responded.exchange(true, std::memory_order_acq_rel)) {
            return;
        }
        try {
            completion->responder(std::move(response));
        } catch (const std::exception& e) {
            LOG_ERROR("异步 IPC 响应回调异常: context={}, error={}", context, e.what());
        } catch (...) {
            LOG_ERROR("异步 IPC 响应回调未知异常: context={}", context);
        }
    }
};

MessageBridge::WorkerPool& MessageBridge::ensureWorkerPool() {
    std::lock_guard guard(g_workerPoolMutex);
    if (m_workerPool) return *m_workerPool;

    auto* pool = new WorkerPool();
    pool->threads.reserve(AsyncWorkerCount);
    pool->workerStates.reserve(AsyncWorkerCount);
    for (size_t i = 0; i < AsyncWorkerCount; ++i) {
        pool->workerStates.push_back(std::make_unique<WorkerPool::WorkerState>());
        auto* workerState = pool->workerStates.back().get();
        pool->threads.emplace_back([pool, workerState]() {
            for (;;) {
                WorkerPool::Job job;
                {
                    std::unique_lock lock(pool->mutex);
                    pool->cv.wait(lock, [pool] { return pool->stopping || !pool->jobs.empty(); });
                    if (pool->jobs.empty()) return;  // stopping 且队列已清空
                    job = std::move(pool->jobs.front());
                    pool->jobs.pop_front();
                    workerState->active = true;
                    workerState->timedOut = false;
                    workerState->startedAt = std::chrono::steady_clock::now();
                    workerState->timeout = job.timeout;
                    workerState->completion = job.completion;
                    pool->watchdogCv.notify_one();
                }
                if (job.internalTask) {
                    try {
                        job.internalTask();
                    } catch (const std::exception& e) {
                        LOG_ERROR("Internal async worker task exception: {}", e.what());
                    } catch (...) {
                        LOG_ERROR("Internal async worker task unknown exception");
                    }
                } else {
                    std::string response = MessageBridge::instance().handleMessage(job.message);
                    WorkerPool::respondOnce(job.completion, std::move(response), "worker");
                }
                {
                    std::lock_guard lock(pool->mutex);
                    workerState->active = false;
                    workerState->timedOut = false;
                    workerState->completion.reset();
                }
                pool->watchdogCv.notify_all();
            }
        });
    }
    pool->watchdog = std::thread([pool]() {
        std::unique_lock lock(pool->mutex);
        auto hasAnyActiveWorker = [pool]() {
            for (const auto& state : pool->workerStates) {
                if (state->active) return true;
            }
            return false;
        };
        while (!pool->stopping) {
            if (!hasAnyActiveWorker() && !pool->circuitOpen) {
                // 空载零唤醒：无在途异步 IPC 任务时深度阻塞，消除每秒空转定时唤醒
                pool->watchdogCv.wait(lock, [&]() {
                    return pool->stopping || pool->circuitOpen || hasAnyActiveWorker();
                });
                if (pool->stopping) break;
            }
            pool->watchdogCv.wait_for(lock, std::chrono::seconds(1),
                                      [pool] { return pool->stopping; });
            if (pool->stopping) break;

            const auto now = std::chrono::steady_clock::now();
            struct TimedOutJob {
                std::shared_ptr<WorkerPool::Completion> completion;
                std::chrono::steady_clock::duration timeout;
            };
            std::vector<TimedOutJob> timedOut;
            size_t stalledWorkers = 0;
            for (const auto& state : pool->workerStates) {
                if (!state->active || now - state->startedAt < state->timeout) continue;
                ++stalledWorkers;
                if (!state->timedOut) {
                    state->timedOut = true;
                    timedOut.push_back({state->completion, state->timeout});
                }
            }

            std::deque<WorkerPool::Job> rejected;
            if (stalledWorkers == pool->workerStates.size()) {
                if (!pool->circuitOpen) {
                    pool->circuitOpen = true;
                    rejected.swap(pool->jobs);
                }
            } else if (pool->circuitOpen) {
                pool->circuitOpen = false;
                LOG_WARN("异步 IPC 熔断器已恢复: availableWorkers={}",
                         pool->workerStates.size() - stalledWorkers);
            }

            lock.unlock();
            for (const auto& job : timedOut) {
                LOG_ERROR("异步 IPC handler 超时: requestId={}, timeoutSeconds={}",
                          job.completion ? job.completion->id : 0,
                          std::chrono::duration_cast<std::chrono::seconds>(job.timeout).count());
                const int id = job.completion ? job.completion->id : 0;
                WorkerPool::respondOnce(
                    job.completion,
                    bridgeErrorResponse(id, -32001, "Async handler timed out"),
                    "watchdog timeout");
            }
            if (!rejected.empty()) {
                LOG_CRITICAL("异步 IPC 所有 worker 均超时，熔断并拒绝排队请求: count={}",
                             rejected.size());
                for (auto& job : rejected) {
                    const int id = job.completion ? job.completion->id : 0;
                    WorkerPool::respondOnce(
                        job.completion,
                        bridgeErrorResponse(id, -32002, "Async bridge circuit is open"),
                        "watchdog circuit breaker");
                }
            }
            lock.lock();
        }
    });
    m_workerPool = pool;
    LOG_DEBUG("异步 IPC 线程池已启动: threads={}", AsyncWorkerCount);
    return *pool;
}

void MessageBridge::shutdownWorkerPool() {
    WorkerPool* pool = nullptr;
    {
        std::lock_guard guard(g_workerPoolMutex);
        pool = m_workerPool;
        m_workerPool = nullptr;
    }
    if (!pool) return;

    std::deque<WorkerPool::Job> abandoned;
    {
        std::lock_guard lock(pool->mutex);
        pool->stopping = true;
        abandoned.swap(pool->jobs);
    }
    pool->cv.notify_all();
    pool->watchdogCv.notify_all();
    if (pool->watchdog.joinable()) pool->watchdog.join();

    // 让仍在排队的请求立刻失败，而不是让前端等到超时。
    for (auto& job : abandoned) {
        const int id = job.completion ? job.completion->id : 0;
        WorkerPool::respondOnce(
            job.completion,
            bridgeErrorResponse(id, -32000, "Bridge is shutting down"),
            "shutdown queue");
    }

    // CRIT-03: 有界排空等待最高 3000ms 让在途工作线程自然完成并 join()；
    // 若在主 UI 线程则泵送已发送跨线程消息与 MainThreadDispatcher 队列防止 AB-BA 死锁，仅当极端超时仍卡死时才降级 detach()。
    constexpr DWORD ShutdownDrainBudgetMs = 3000;
    const bool onUiThread = MainThreadDispatcher::instance().isOwnerThread();
    if (!onUiThread) {
        std::unique_lock lock(pool->mutex);
        pool->watchdogCv.wait_for(
            lock, std::chrono::milliseconds(ShutdownDrainBudgetMs), [pool] {
                return std::none_of(pool->workerStates.begin(), pool->workerStates.end(),
                                    [](const auto& s) { return s->active; });
            });
    }

    const ULONGLONG deadlineTick = GetTickCount64() + ShutdownDrainBudgetMs;
    bool leakedForStalledWorkers = false;
    for (size_t i = 0; i < pool->threads.size(); ++i) {
        auto& thread = pool->threads[i];
        if (!thread.joinable()) continue;

        bool joinedCleanly = false;
        if (onUiThread) {
            MainThreadDispatcher::instance().drain();
            const ULONGLONG nowTick = GetTickCount64();
            const DWORD remainingMs = nowTick < deadlineTick
                ? static_cast<DWORD>(deadlineTick - nowTick)
                : 0;
            if (remainingMs > 0) {
                joinedCleanly = joinWorkerWhilePumpingSentMessages(thread, remainingMs);
            } else {
                HANDLE hThread = static_cast<HANDLE>(thread.native_handle());
                if (!hThread || WaitForSingleObject(hThread, 0) == WAIT_OBJECT_0) {
                    thread.join();
                    joinedCleanly = true;
                } else {
                    thread.detach();
                    joinedCleanly = false;
                }
            }
        } else {
            HANDLE hThread = static_cast<HANDLE>(thread.native_handle());
            const ULONGLONG nowTick = GetTickCount64();
            const DWORD remainingMs = nowTick < deadlineTick
                ? static_cast<DWORD>(deadlineTick - nowTick)
                : 0;
            if (!hThread || WaitForSingleObject(hThread, std::min<DWORD>(remainingMs, 50)) == WAIT_OBJECT_0) {
                thread.join();
                joinedCleanly = true;
            } else {
                thread.detach();
                joinedCleanly = false;
            }
        }

        if (!joinedCleanly) {
            std::shared_ptr<WorkerPool::Completion> activeCompletion;
            {
                std::lock_guard lock(pool->mutex);
                if (pool->workerStates[i]->active) {
                    activeCompletion = pool->workerStates[i]->completion;
                }
            }
            if (activeCompletion) {
                const int id = activeCompletion->id;
                WorkerPool::respondOnce(
                    activeCompletion,
                    bridgeErrorResponse(id, -32000, "Bridge shut down while handler was running"),
                    "shutdown active worker");
            }
            leakedForStalledWorkers = true;
            g_hasQuarantinedHandlers.store(true, std::memory_order_release);
        }
    }

    if (leakedForStalledWorkers) {
        LOG_CRITICAL("异步 IPC 关闭时仍有 handler 卡住；已脱离线程并保留池状态以避免 join 死锁/UAF");
    } else {
        delete pool;
        LOG_DEBUG("异步 IPC 线程池已关闭");
    }
}

void MessageBridge::markMethodAsync(const std::string& method) {
    {
        std::unique_lock lock(m_mutex);
        m_asyncMethods.insert(method);
    }
    ensureWorkerPool();
    LOG_DEBUG("IPC 方法已标记为异步执行: {}", method);
}

void MessageBridge::handleMessageAsync(const std::string& messageJson, AsyncResponder responder) {
    if (!responder) return;

    const size_t maxBytes = resolveBridgeMessageSizeLimit(messageJson);
    if (messageJson.size() > maxBytes) {
        const int rejectedId = extractFallbackRequestId(messageJson);
        LOG_WARN("拒绝过大的异步 IPC 消息: {} bytes", messageJson.size());
        responder(bridgeErrorResponse(rejectedId, -32600, "Request exceeds size limit"));
        return;
    }

    int id = 0;
    bool runAsync = false;
    std::string method;
    if (tryFastExtractJsonRpcHeader(messageJson, id, method)) {
        std::shared_lock lock(m_mutex);
        runAsync = m_asyncMethods.find(method) != m_asyncMethods.end();
    } else {
        try {
            auto request = json::parse(messageJson);
            id = request.value("id", 0);
            method = request.value("method", "");
            std::shared_lock lock(m_mutex);
            runAsync = m_asyncMethods.find(method) != m_asyncMethods.end();
        } catch (...) {
            // 解析失败时交给同步路径，由它统一产出格式正确的错误响应。
            runAsync = false;
        }
    }

    if (!runAsync) {
        responder(handleMessage(messageJson));
        return;
    }

    auto& pool = ensureWorkerPool();
    auto completion = std::make_shared<WorkerPool::Completion>(id, std::move(responder));
    std::shared_ptr<WorkerPool::Completion> rejected;
    std::shared_ptr<WorkerPool::Completion> evicted;
    std::string rejectionMessage;
    {
        std::lock_guard lock(pool.mutex);
        if (pool.stopping) {
            rejected = completion;
            rejectionMessage = "Bridge is shutting down";
        } else if (pool.circuitOpen) {
            rejected = completion;
            rejectionMessage = "Async bridge circuit is open";
        } else {
            if (pool.jobs.size() >= MaxQueuedAsyncJobs) {
                evicted = std::move(pool.jobs.front().completion);
                pool.jobs.pop_front();
            }
            const auto timeout = asyncJobTimeoutForMethod(method);
            pool.jobs.push_back(WorkerPool::Job{messageJson, completion, {}, timeout});
        }
    }
    if (rejected) {
        WorkerPool::respondOnce(
            rejected,
            bridgeErrorResponse(id, pool.stopping ? -32000 : -32002, rejectionMessage),
            "enqueue rejected");
        return;
    }
    pool.cv.notify_one();

    if (evicted) {
        LOG_WARN("异步 IPC 队列过载, 丢弃最旧的待处理请求");
        WorkerPool::respondOnce(
            evicted,
            bridgeErrorResponse(evicted->id, -32000,
                                "Request dropped: bridge queue overloaded"),
            "queue eviction");
    }
}

bool MessageBridge::hasHandler(const std::string& method) const {
    std::shared_lock lock(m_mutex);
    auto it = m_handlers.find(method);
    if (it == m_handlers.end()) return false;
    std::lock_guard slotLock(it->second->mutex);
    return it->second->accepting &&
           (static_cast<bool>(it->second->handler) || static_cast<bool>(it->second->rawHandler));
}

json MessageBridge::invokeHandler(const std::string& method, const json& params) {
    std::shared_ptr<HandlerSlot> slot;
    {
        std::shared_lock lock(m_mutex);
        auto it = m_handlers.find(method);
        if (it != m_handlers.end()) slot = it->second;
    }
    if (!slot) return {{"error", "handler not found"}};
    bool useRawHandler = false;
    {
        std::lock_guard slotLock(slot->mutex);
        if (!slot->accepting || (!slot->handler && !slot->rawHandler)) {
            return {{"error", "handler not accepting"}};
        }
        ++slot->activeCalls;
        useRawHandler = static_cast<bool>(slot->rawHandler);
    }
    json result;
    try {
        if (useRawHandler) {
            const std::string raw = slot->rawHandler(params);
            result = raw.empty() ? json(nullptr) : json::parse(raw);
        } else {
            result = slot->handler(params);
            if (result.is_object() && result.size() == 1 &&
                result.contains("__raw_json_result") &&
                result["__raw_json_result"].is_string()) {
                result = json::parse(result["__raw_json_result"].get_ref<const std::string&>());
            }
        }
    } catch (const std::exception& e) {
        std::lock_guard slotLock(slot->mutex);
        if (--slot->activeCalls == 0) slot->idle.notify_all();
        return {{"error", e.what()}};
    } catch (...) {
        std::lock_guard slotLock(slot->mutex);
        if (--slot->activeCalls == 0) slot->idle.notify_all();
        return {{"error", "unknown error"}};
    }
    {
        std::lock_guard slotLock(slot->mutex);
        if (--slot->activeCalls == 0) slot->idle.notify_all();
    }
    return result;
}

void MessageBridge::registerEventPusher(const std::string& name, EventPusher pusher) {
    std::unique_lock lock(m_mutex);
    if (pusher) {
        m_eventPushers[name] = std::move(pusher);
        LOG_DEBUG("事件推送器已设置");
    } else {
        m_eventPushers.erase(name);
    }
}

void MessageBridge::unregisterEventPusher(const std::string& name) {
    std::unique_lock lock(m_mutex);
    m_eventPushers.erase(name);
}

void MessageBridge::clearHandlers() {
    // Stop async dispatch first: queued jobs look their handler up at execution
    // time, so draining them before clearing m_handlers avoids spurious
    // "method not found" responses during shutdown.
    shutdownWorkerPool();

    // std::function destructors may release objects whose cleanup re-enters the
    // bridge. Move callbacks out while locked, then destroy them without
    // holding m_mutex to avoid shutdown deadlocks.
    std::vector<std::shared_ptr<HandlerSlot>> handlers;
    std::unordered_map<std::string, EventPusher> pushers;
    {
        std::unique_lock lock(m_mutex);
        handlers.reserve(m_handlers.size());
        for (auto& [_, slot] : m_handlers) handlers.push_back(std::move(slot));
        m_handlers.clear();
        m_asyncMethods.clear();
        pushers.swap(m_eventPushers);
    }
    pushers.clear();
    retireSlots(std::move(handlers), true);
    LOG_INFO("IPC 处理器与事件推送器已清空");
}

void MessageBridge::pushEvent(const std::string& eventName, const json& data) {
    std::vector<EventPusher> pushers;
    {
        std::shared_lock lock(m_mutex);
        pushers.reserve(m_eventPushers.size());
        for (const auto& [_, p] : m_eventPushers) {
            if (p) pushers.push_back(p);
        }
    }
    for (const auto& pusher : pushers) {
        try {
            pusher(eventName, data);
        } catch (...) {
        }
    }
    LOG_TRACE("推送事件到前端: event={}", eventName);
}

namespace {

bool isCoreBuiltinPlugin(const std::string& id) {
    return id == "gesture" || id == "capture" || id == "search" ||
           id == "keycast" || id == "dialogenhancer" || id == "dialog_enhancer" ||
           id == "spotlight" || id == "clipboard" || id == "remote_boost" || id == "remote" ||
           id == "text_expander" || id == "textexpander" ||
           id == "picasa_viewer" || id == "picasaviewer" ||
           id == "window_manager" || id == "windowmanager" ||
           id == "keyboard_remapper" || id == "keyboardremapper" ||
           id == "file_locksmith" || id == "filelocksmith" ||
           id == "quick_look" || id == "quicklook" ||
           id == "todo" || id == "todo_list" || id == "todolist";
}

constexpr wchar_t PicasaViewerExeName[] = L"Tools3000_Picasa_Viewer.exe";
constexpr wchar_t PicasaViewerProgIdW[] = L"Tools3000.PicasaViewer";
constexpr wchar_t PicasaViewerFileAssocRegPath[] =
    L"Software\\Tools3000\\PicasaViewer\\Capabilities\\FileAssociations";
constexpr DWORD PicasaViewerCliTimeoutMs = 10000;

constexpr std::string_view PicasaViewerSupportedExtensions[] = {
    "jpg", "jpeg", "jpe", "jfif", "pjpeg",
    "png", "apng",
    "webp",
    "gif",
    "bmp", "dib", "rle",
    "ico", "cur",
    "tif", "tiff",
    "svg", "svgz",
    "avif", "heic", "heif", "hif",
    "wdp", "hdp", "jxr",
    "tga", "qoi", "ppm", "pgm", "pbm", "dds",
    "dng", "cr2", "cr3", "nef", "arw", "orf", "rw2", "pef", "raf", "srw",
};

std::filesystem::path getPicasaViewerExePath() {
    return WinUtils::getExeDirectory() / PicasaViewerExeName;
}

bool isSafePicasaViewerBinary(const std::filesystem::path& exePath) noexcept {
    if (exePath.empty()) return false;
    std::error_code ec;
    if (!std::filesystem::exists(exePath, ec) || !std::filesystem::is_regular_file(exePath, ec)) {
        return false;
    }
    const DWORD dirAttrs = GetFileAttributesW(exePath.parent_path().c_str());
    const DWORD fileAttrs = GetFileAttributesW(exePath.c_str());
    if (dirAttrs == INVALID_FILE_ATTRIBUTES || fileAttrs == INVALID_FILE_ATTRIBUTES) {
        return false;
    }
    return ((dirAttrs & FILE_ATTRIBUTE_REPARSE_POINT) == 0) &&
           ((fileAttrs & FILE_ATTRIBUTE_REPARSE_POINT) == 0);
}

std::wstring buildPicasaViewerLangArg() {
    const std::string configured = ConfigManager::instance().get<std::string>("/general/language", "auto");
    if (UiI18n::isFollowSystemSetting(configured)) {
        return L"";
    }
    const std::string lang = UiI18n::isCustomLanguageSetting(configured)
        ? UiI18n::getEffectiveLanguageTag()
        : configured;
    if (lang.empty() || lang.size() > 16) {
        return L"";
    }
    for (unsigned char ch : lang) {
        const bool ok = (ch >= 'a' && ch <= 'z') || (ch >= 'A' && ch <= 'Z') ||
                        (ch >= '0' && ch <= '9') || ch == '-' || ch == '_';
        if (!ok) {
            return L"";
        }
    }
    return L"--lang " + WinUtils::utf8ToWstring(lang);
}

std::wstring readHkcuRegString(const std::wstring& subKey, const wchar_t* valueName) {
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, subKey.c_str(), 0, KEY_READ, &hKey) != ERROR_SUCCESS) {
        return L"";
    }
    wchar_t buf[260]{};
    DWORD bytes = static_cast<DWORD>(sizeof(buf));
    DWORD type = 0;
    const LONG st = RegQueryValueExW(
        hKey, valueName, nullptr, &type, reinterpret_cast<LPBYTE>(buf), &bytes);
    RegCloseKey(hKey);
    if (st != ERROR_SUCCESS || type != REG_SZ || bytes < sizeof(wchar_t)) {
        return L"";
    }
    const size_t chars = std::min<size_t>(bytes / sizeof(wchar_t), std::size(buf) - 1);
    buf[chars] = L'\0';
    return std::wstring(buf);
}

bool isPicasaViewerEffectiveDefaultForExt(const std::string& extLower) {
    const std::wstring dotExt = L"." + WinUtils::utf8ToWstring(extLower);
    const std::wstring userChoicePath =
        L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\" + dotExt + L"\\UserChoice";
    const std::wstring userChoiceProgId = readHkcuRegString(userChoicePath, L"ProgId");
    if (!userChoiceProgId.empty()) {
        return _wcsicmp(userChoiceProgId.c_str(), PicasaViewerProgIdW) == 0;
    }
    const std::wstring classesPath = L"Software\\Classes\\" + dotExt;
    const std::wstring defaultProgId = readHkcuRegString(classesPath, nullptr);
    return _wcsicmp(defaultProgId.c_str(), PicasaViewerProgIdW) == 0;
}

bool isExtLockedByOtherUserChoice(const std::string& extLower) {
    const std::wstring dotExt = L"." + WinUtils::utf8ToWstring(extLower);
    const std::wstring userChoicePath =
        L"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\FileExts\\" + dotExt + L"\\UserChoice";
    const std::wstring userChoiceProgId = readHkcuRegString(userChoicePath, L"ProgId");
    return !userChoiceProgId.empty() && _wcsicmp(userChoiceProgId.c_str(), PicasaViewerProgIdW) != 0;
}

std::vector<std::string> queryPicasaViewerRegisteredExtensions() {
    std::vector<std::string> result;
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, PicasaViewerFileAssocRegPath, 0, KEY_READ, &hKey) != ERROR_SUCCESS) {
        return result;
    }

    std::unordered_set<std::string> dedup;
    wchar_t valueName[128]{};
    wchar_t valueData[256]{};
    for (DWORD index = 0;; ++index) {
        DWORD nameLen = static_cast<DWORD>(std::size(valueName));
        DWORD dataBytes = static_cast<DWORD>(sizeof(valueData));
        DWORD valueType = 0;
        const LONG status = RegEnumValueW(
            hKey, index, valueName, &nameLen, nullptr, &valueType,
            reinterpret_cast<LPBYTE>(valueData), &dataBytes);
        if (status == ERROR_NO_MORE_ITEMS) {
            break;
        }
        if (status != ERROR_SUCCESS || valueType != REG_SZ || dataBytes < sizeof(wchar_t)) {
            continue;
        }
        const size_t dataChars = std::min<size_t>(dataBytes / sizeof(wchar_t), std::size(valueData) - 1);
        valueData[dataChars] = L'\0';
        if (wcscmp(valueData, PicasaViewerProgIdW) != 0) {
            continue;
        }
        std::wstring extW(valueName, nameLen);
        if (!extW.empty() && extW.front() == L'.') {
            extW.erase(extW.begin());
        }
        std::string ext = WinUtils::wstringToUtf8(extW);
        std::transform(ext.begin(), ext.end(), ext.begin(), [](unsigned char ch) {
            return static_cast<char>(std::tolower(ch));
        });
        if (!ext.empty() && dedup.insert(ext).second) {
            result.push_back(std::move(ext));
        }
    }
    RegCloseKey(hKey);
    std::sort(result.begin(), result.end());
    return result;
}

bool runPicasaViewerCliSync(const std::wstring& args, std::string& error) {
    const auto exePath = getPicasaViewerExePath();
    if (!isSafePicasaViewerBinary(exePath)) {
        error = "Tools3000_Picasa_Viewer.exe not found";
        return false;
    }

    std::wstring cmdLine = L"\"" + exePath.wstring() + L"\"";
    if (!args.empty()) {
        cmdLine += L" ";
        cmdLine += args;
    }

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    PROCESS_INFORMATION pi{};
    const BOOL created = CreateProcessW(
        exePath.c_str(),
        cmdLine.data(),
        nullptr,
        nullptr,
        FALSE,
        CREATE_NO_WINDOW,
        nullptr,
        exePath.parent_path().c_str(),
        &si,
        &pi);
    if (!created) {
        error = "CreateProcessW failed (" + std::to_string(GetLastError()) + ")";
        return false;
    }

    const DWORD waitResult = WaitForSingleObject(pi.hProcess, PicasaViewerCliTimeoutMs);
    DWORD exitCode = 1;
    if (waitResult == WAIT_OBJECT_0) {
        GetExitCodeProcess(pi.hProcess, &exitCode);
    } else {
        TerminateProcess(pi.hProcess, 1);
        error = "Picasa viewer CLI timed out";
    }
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);

    if (waitResult != WAIT_OBJECT_0) {
        return false;
    }
    if (exitCode != 0) {
        error = "Picasa viewer CLI exited with code " + std::to_string(exitCode);
        return false;
    }
    return true;
}

bool launchPicasaViewerDetached(const std::wstring& args, std::string& error) {
    const auto exePath = getPicasaViewerExePath();
    if (!isSafePicasaViewerBinary(exePath)) {
        error = "Tools3000_Picasa_Viewer.exe not found";
        return false;
    }

    std::wstring cmdLine = L"\"" + exePath.wstring() + L"\"";
    if (!args.empty()) {
        cmdLine += L" ";
        cmdLine += args;
    }

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    PROCESS_INFORMATION pi{};
    const BOOL created = CreateProcessW(
        exePath.c_str(),
        cmdLine.data(),
        nullptr,
        nullptr,
        FALSE,
        0,
        nullptr,
        exePath.parent_path().c_str(),
        &si,
        &pi);
    if (!created) {
        error = "CreateProcessW failed (" + std::to_string(GetLastError()) + ")";
        return false;
    }
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    return true;
}

bool getConfiguredPicasaViewerEnabled() {
    auto& cfg = ConfigManager::instance();
    if (cfg.has("/plugins/picasa_viewer/enabled")) {
        return cfg.get<bool>("/plugins/picasa_viewer/enabled", false);
    }
    if (cfg.has("/picasa_viewer/enabled")) {
        return cfg.get<bool>("/picasa_viewer/enabled", false);
    }
    return false;
}

bool reconcilePicasaViewerEnabledFromRegistry() {
    const auto exePath = getPicasaViewerExePath();
    const bool installed = isSafePicasaViewerBinary(exePath);
    const bool configured = getConfiguredPicasaViewerEnabled();
    if (!installed) {
        return false;
    }
    const auto registered = queryPicasaViewerRegisteredExtensions();
    const bool actualEnabled = !registered.empty();
    if (actualEnabled != configured) {
        ConfigManager::instance().set<bool>("/picasa_viewer/enabled", actualEnabled);
        ConfigManager::instance().set<bool>("/plugins/picasa_viewer/enabled", actualEnabled);
        return true;
    }
    return false;
}

constexpr const wchar_t* kPicasaViewerPrefsRegPath = L"Software\\Tools3000\\PicasaViewer\\Preferences";
constexpr const wchar_t* kPicasaViewerDefaultZoomRegName = L"DefaultZoomMode";
constexpr const wchar_t* kPicasaViewerDefaultWindowModeRegName = L"DefaultWindowMode";

std::string normalizePicasaDefaultWindowMode(std::string raw) {
    std::transform(raw.begin(), raw.end(), raw.begin(),
                   [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
    if (raw == "windowed" || raw == "window" || raw == "standalone") return "windowed";
    return "overlay";
}

std::optional<std::string> readPicasaDefaultWindowModeFromRegistry() {
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, kPicasaViewerPrefsRegPath, 0, KEY_READ, &hKey) != ERROR_SUCCESS) {
        return std::nullopt;
    }
    DWORD type = 0;
    DWORD byteLen = 0;
    std::optional<std::string> result;
    if (RegQueryValueExW(hKey, kPicasaViewerDefaultWindowModeRegName, nullptr, &type, nullptr, &byteLen) == ERROR_SUCCESS &&
        (type == REG_SZ || type == REG_EXPAND_SZ) && byteLen >= sizeof(wchar_t) && byteLen <= 128) {
        std::wstring buf(byteLen / sizeof(wchar_t), L'\0');
        if (RegQueryValueExW(hKey, kPicasaViewerDefaultWindowModeRegName, nullptr, &type,
                             reinterpret_cast<LPBYTE>(buf.data()), &byteLen) == ERROR_SUCCESS) {
            while (!buf.empty() && buf.back() == L'\0') buf.pop_back();
            if (!buf.empty()) {
                result = normalizePicasaDefaultWindowMode(WinUtils::wstringToUtf8(buf));
            }
        }
    }
    RegCloseKey(hKey);
    return result;
}

bool writePicasaDefaultWindowModeToRegistry(const std::string& normalizedMode) {
    HKEY hKey = nullptr;
    if (RegCreateKeyExW(HKEY_CURRENT_USER, kPicasaViewerPrefsRegPath, 0, nullptr,
                        REG_OPTION_NON_VOLATILE, KEY_WRITE, nullptr, &hKey, nullptr) != ERROR_SUCCESS) {
        return false;
    }
    const std::wstring wideVal = WinUtils::utf8ToWstring(normalizedMode);
    const DWORD byteLen = static_cast<DWORD>((wideVal.size() + 1) * sizeof(wchar_t));
    const LSTATUS st = RegSetValueExW(
        hKey, kPicasaViewerDefaultWindowModeRegName, 0, REG_SZ,
        reinterpret_cast<const BYTE*>(wideVal.c_str()), byteLen);
    RegCloseKey(hKey);
    return st == ERROR_SUCCESS;
}

std::string resolvePicasaDefaultWindowMode() {
    auto& cfg = ConfigManager::instance();
    if (const auto regVal = readPicasaDefaultWindowModeFromRegistry(); regVal.has_value()) {
        if (cfg.get<std::string>("/picasa_viewer/defaultWindowMode", "") != *regVal) {
            cfg.set<std::string>("/picasa_viewer/defaultWindowMode", *regVal);
        }
        return *regVal;
    }
    const std::string cfgVal = normalizePicasaDefaultWindowMode(
        cfg.get<std::string>("/picasa_viewer/defaultWindowMode", "overlay"));
    if (cfgVal != "overlay") {
        (void)writePicasaDefaultWindowModeToRegistry(cfgVal);
    }
    return cfgVal;
}

std::string normalizePicasaDefaultZoomMode(std::string raw) {
    std::transform(raw.begin(), raw.end(), raw.begin(),
                   [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
    if (raw == "100" || raw == "100%" || raw == "1" || raw == "1.0") return "100";
    if (raw == "auto_dpi" || raw == "auto" || raw == "dpi") return "auto_dpi";
    if (raw == "125" || raw == "125%" || raw == "1.25") return "125";
    if (raw == "150" || raw == "150%" || raw == "1.5") return "150";
    if (raw == "200" || raw == "200%" || raw == "2" || raw == "2.0") return "200";
    if (raw == "300" || raw == "300%" || raw == "3" || raw == "3.0") return "300";
    if (raw == "400" || raw == "400%" || raw == "4" || raw == "4.0") return "400";
    if (raw == "fit" || raw == "fit_screen" || raw == "screen") return "fit";
    return "auto_dpi";
}

std::optional<std::string> readPicasaDefaultZoomFromRegistry() {
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(HKEY_CURRENT_USER, kPicasaViewerPrefsRegPath, 0, KEY_READ, &hKey) != ERROR_SUCCESS) {
        return std::nullopt;
    }
    DWORD type = 0;
    DWORD byteLen = 0;
    std::optional<std::string> result;
    if (RegQueryValueExW(hKey, kPicasaViewerDefaultZoomRegName, nullptr, &type, nullptr, &byteLen) == ERROR_SUCCESS &&
        (type == REG_SZ || type == REG_EXPAND_SZ) && byteLen >= sizeof(wchar_t) && byteLen <= 128) {
        std::wstring buf(byteLen / sizeof(wchar_t), L'\0');
        if (RegQueryValueExW(hKey, kPicasaViewerDefaultZoomRegName, nullptr, &type,
                             reinterpret_cast<LPBYTE>(buf.data()), &byteLen) == ERROR_SUCCESS) {
            while (!buf.empty() && buf.back() == L'\0') buf.pop_back();
            if (!buf.empty()) {
                result = normalizePicasaDefaultZoomMode(WinUtils::wstringToUtf8(buf));
            }
        }
    }
    RegCloseKey(hKey);
    return result;
}

bool writePicasaDefaultZoomToRegistry(const std::string& normalizedMode) {
    HKEY hKey = nullptr;
    if (RegCreateKeyExW(HKEY_CURRENT_USER, kPicasaViewerPrefsRegPath, 0, nullptr,
                        REG_OPTION_NON_VOLATILE, KEY_WRITE, nullptr, &hKey, nullptr) != ERROR_SUCCESS) {
        return false;
    }
    const std::wstring wideVal = WinUtils::utf8ToWstring(normalizedMode);
    const DWORD byteLen = static_cast<DWORD>((wideVal.size() + 1) * sizeof(wchar_t));
    const LSTATUS st = RegSetValueExW(
        hKey, kPicasaViewerDefaultZoomRegName, 0, REG_SZ,
        reinterpret_cast<const BYTE*>(wideVal.c_str()), byteLen);
    RegCloseKey(hKey);
    return st == ERROR_SUCCESS;
}

std::string resolvePicasaDefaultZoomMode() {
    auto& cfg = ConfigManager::instance();
    if (const auto regVal = readPicasaDefaultZoomFromRegistry(); regVal.has_value()) {
        if (cfg.get<std::string>("/picasa_viewer/defaultZoomMode", "") != *regVal) {
            cfg.set<std::string>("/picasa_viewer/defaultZoomMode", *regVal);
        }
        return *regVal;
    }
    const std::string cfgVal = normalizePicasaDefaultZoomMode(
        cfg.get<std::string>("/picasa_viewer/defaultZoomMode", "auto_dpi"));
    if (cfgVal != "auto_dpi") {
        (void)writePicasaDefaultZoomToRegistry(cfgVal);
    }
    return cfgVal;
}

json buildPicasaViewerStatusJson() {
    const auto exePath = getPicasaViewerExePath();
    const bool installed = isSafePicasaViewerBinary(exePath);
    const auto registered = queryPicasaViewerRegisteredExtensions();
    const bool configured = getConfiguredPicasaViewerEnabled();
    // 双向状态对账：以 HKCU 真实关联存在性为准收敛外部 --config/--register/--unregister 改动
    bool enabled = installed && configured;
    if (installed && ((!registered.empty()) != configured)) {
        enabled = !registered.empty();
        ConfigManager::instance().set<bool>("/picasa_viewer/enabled", enabled);
        ConfigManager::instance().set<bool>("/plugins/picasa_viewer/enabled", enabled);
    }

    std::vector<std::string> effectiveDefaults;
    size_t userChoiceLockedCount = 0;
    for (const auto& ext : registered) {
        if (isPicasaViewerEffectiveDefaultForExt(ext)) {
            effectiveDefaults.push_back(ext);
        } else if (isExtLockedByOtherUserChoice(ext)) {
            ++userChoiceLockedCount;
        }
    }

    json supportedArr = json::array();
    for (const auto ext : PicasaViewerSupportedExtensions) {
        supportedArr.push_back(std::string(ext));
    }
    const size_t supportedCount = std::size(PicasaViewerSupportedExtensions);
    return {
        {"enabled", enabled},
        {"installed", installed},
        {"exePath", WinUtils::wstringToUtf8(exePath.wstring())},
        {"registeredExtensions", registered},
        {"registeredCount", registered.size()},
        {"effectiveDefaultExtensions", effectiveDefaults},
        {"effectiveDefaultCount", effectiveDefaults.size()},
        {"userChoiceLockedCount", userChoiceLockedCount},
        {"supportedExtensions", std::move(supportedArr)},
        {"supportedCount", supportedCount},
        {"allAssociated", installed && registered.size() >= supportedCount},
        {"defaultZoomMode", resolvePicasaDefaultZoomMode()},
        {"defaultWindowMode", resolvePicasaDefaultWindowMode()},
    };
}

bool launchPicasaViewerConfigAndWatch(const std::wstring& args, std::string& error) {
    const auto exePath = getPicasaViewerExePath();
    if (!isSafePicasaViewerBinary(exePath)) {
        error = "Tools3000_Picasa_Viewer.exe not found";
        return false;
    }

    std::wstring cmdLine = L"\"" + exePath.wstring() + L"\"";
    if (!args.empty()) {
        cmdLine += L" ";
        cmdLine += args;
    }

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    PROCESS_INFORMATION pi{};
    const BOOL created = CreateProcessW(
        exePath.c_str(),
        cmdLine.data(),
        nullptr,
        nullptr,
        FALSE,
        0,
        nullptr,
        exePath.parent_path().c_str(),
        &si,
        &pi);
    if (!created) {
        error = "CreateProcessW failed (" + std::to_string(GetLastError()) + ")";
        return false;
    }
    CloseHandle(pi.hThread);
    HANDLE hProcess = pi.hProcess;
    std::thread([hProcess]() {
        WaitForSingleObject(hProcess, INFINITE);
        CloseHandle(hProcess);
        reconcilePicasaViewerEnabledFromRegistry();
        const auto status = buildPicasaViewerStatusJson();
        const bool nowEnabled = status.value("enabled", false);
        MessageBridge::instance().pushEvent("picasa_viewer:stateChanged", status);
        MessageBridge::instance().pushEvent("plugins:changed", {{"id", "picasa_viewer"}, {"enabled", nowEnabled}});
    }).detach();
    return true;
}

bool applyPicasaViewerEnabledState(bool enabled, std::string& error) {
    const auto exePath = getPicasaViewerExePath();
    const bool installed = isSafePicasaViewerBinary(exePath);
    if (enabled) {
        if (!installed) {
            error = "Tools3000_Picasa_Viewer.exe not found";
            LOG_ERROR("Picasa 图片查看器启用失败，无法完成文件关联: {}", error);
            return false;
        }
        if (!runPicasaViewerCliSync(L"--register-silent", error)) {
            LOG_ERROR("Picasa 图片查看器启用失败，无法完成文件关联: {}", error);
            return false;
        }
        ConfigManager::instance().set<bool>("/picasa_viewer/enabled", true);
        ConfigManager::instance().set<bool>("/plugins/picasa_viewer/enabled", true);
        const auto status = buildPicasaViewerStatusJson();
        LOG_INFO("Picasa 图片查看器已启用并自动关联全部支持的图片格式: count={}",
                 status.value("registeredCount", 0));
        MessageBridge::instance().pushEvent("picasa_viewer:stateChanged", status);
        MessageBridge::instance().pushEvent("plugins:changed", {{"id", "picasa_viewer"}, {"enabled", true}});
        return true;
    }

    if (installed) {
        std::string unregErr;
        if (!runPicasaViewerCliSync(L"--unregister-silent", unregErr)) {
            LOG_WARN("Picasa 图片查看器关闭时清理文件关联失败: {}", unregErr);
        }
    }
    ConfigManager::instance().set<bool>("/picasa_viewer/enabled", false);
    ConfigManager::instance().set<bool>("/plugins/picasa_viewer/enabled", false);
    const auto status = buildPicasaViewerStatusJson();
    LOG_INFO("Picasa 图片查看器已关闭并自动清理文件关联");
    MessageBridge::instance().pushEvent("picasa_viewer:stateChanged", status);
    MessageBridge::instance().pushEvent("plugins:changed", {{"id", "picasa_viewer"}, {"enabled", false}});
    return true;
}

void releasePluginResourcesAndTrim() {
    tools3000::core::WinUtils::trimWorkingSet();
}

void syncFullscreenRuntimeState() {
    HWND fg = GetForegroundWindow();
    const bool gestureBypassEnabled =
        ConfigManager::instance().get<bool>("/gesture/autoBypassFullscreen", true);
    const bool suspendHotkeys =
        fg && WinUtils::shouldSuspendHotkeysForWindow(fg);
    const bool suspendGestures =
        gestureBypassEnabled && fg && WinUtils::shouldSuspendGesturesForWindow(fg);

    auto& hotkeyMgr = HotkeyManager::instance();
    if (hotkeyMgr.isFullscreenSuspended() != suspendHotkeys) {
        hotkeyMgr.setFullscreenSuspended(suspendHotkeys);
    }

    auto& mouseHook = MouseHook::instance();
    if (mouseHook.isFullscreenSuspended() != suspendGestures) {
        mouseHook.setFullscreenSuspended(suspendGestures);
        if (suspendGestures) {
            EventBus::instance().publish(CancelTransientUiEvent{});
        }
    }
}

}  // namespace

void MessageBridge::registerBuiltinHandlers() {
    for (const char* method : {
             "plugins.setEnabled",
             "plugins.getAll",
             "app.restart",
             "app.restartElevated",
             "app.restartDemoted",
             "app.installUpdate",
             "general.getSettings",
             "general.updateSettings",
             "general.getPrivacyPingPreview",
             "autoStart.set",
             "config.export",
             "config.import",
             "config.reset",
             "capture.browseDirectory",
             "window.getOpenWindows",
             "window.startScreenPick",
             "window.cancelScreenPick",
             "system.getProcessIcons",
             "picasaViewer.getStatus",
             "picasaViewer.updateSettings",
             "picasaViewer.associateAll",
             "picasaViewer.unassociateAll",
             "picasaViewer.openFormatConfig",
             "picasaViewer.openDefaultApps",
             "picasaViewer.launchViewer",
             "windowManager.getSettings",
             "windowManager.updateSettings",
             "windowManager.execAction",
             "windowManager.getMonitors",
             "windowManager.getVirtualDesktops",
             "windowManager.captureWorkspace",
             "windowManager.startWorkspaceCapture",
             "windowManager.createWorkspaceShortcut",
             "windowManager.auditBindings",
             "windowManager.cleanStaleBindings",
             "windowManager.previewBorderStyle",
             "windowManager.importPowerToysLayouts",
             "windowManager.getRuntimeStats",
             "windowManager.browseFolder",
             "windowManager.browseExecutable",
             "search.browseFolder",
             "general.getFileManagerConfig",
             "general.updateFileManagerConfig",
             "general.browseFileManagerExe",
             "general.testFileManager",
             "keyboardRemapper.updateSettings",
             "keyboardRemapper.applyPreset",
             "keyboardRemapper.testLaunchProgram",
             "keyboardRemapper.browseProgram",
         }) {
        markMethodAsync(method);
    }

    // 后台异步预热开机自启状态原子缓存：投递至受管 WorkerPool 执行，杜绝裸 detach 线程逃逸生命周期管控
    static std::once_flag s_warmupOnce;
    std::call_once(s_warmupOnce, [this]() {
        auto& pool = ensureWorkerPool();
        bool enqueued = false;
        {
            std::lock_guard lock(pool.mutex);
            if (!pool.stopping) {
                WorkerPool::Job warmupJob;
                warmupJob.internalTask = []() { getCachedAutoStart(true); };
                warmupJob.timeout = DefaultAsyncJobTimeout;
                pool.jobs.push_back(std::move(warmupJob));
                enqueued = true;
            }
        }
        if (enqueued) {
            pool.cv.notify_one();
        }
    });

    registerHandler("plugins.getAll", [](const json&) -> json {
        auto statuses = PluginManager::instance().getPluginStatuses();
        json plugins = json::array();
        std::unordered_set<std::string> existingIds;
        for (const auto& plugin : statuses) {
            existingIds.insert(plugin.id);
            const bool isExt = !isCoreBuiltinPlugin(plugin.id);
            plugins.push_back({
                {"id", plugin.id},
                {"name", plugin.name},
                {"version", plugin.version},
                {"fileName", plugin.fileName},
                {"abiVersion", plugin.abiVersion},
                {"capabilities", plugin.capabilities},
                {"permissions", plugin.permissions},
                {"executionModel", plugin.executionModel},
                {"enabled", plugin.enabled},
                {"active", plugin.active},
                {"restartRequired", plugin.restartRequired},
                {"state", plugin.state},
                {"error", plugin.error},
                {"isExtension", isExt}
            });
        }

        // 内置核心模块：鼠标演示与特效 (spotlight)
        const bool spotlightEnabled = ConfigManager::instance().has("/plugins/spotlight/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/spotlight/enabled", true)
            : ConfigManager::instance().get<bool>("/spotlight/enabled", true);
        plugins.push_back({
            {"id", "spotlight"},
            {"name", "鼠标演示与特效"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000.exe"},
            {"abiVersion", 1},
            {"capabilities", {"spotlight", "click-ripple", "mouse-trail"}},
            {"permissions", {"low-level-mouse-hook", "direct2d-overlay"}},
            {"executionModel", "trusted-native-in-process"},
            {"enabled", spotlightEnabled},
            {"active", spotlightEnabled},
            {"restartRequired", false},
            {"state", spotlightEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("spotlight");

        // 内置核心模块：远程协助增强 (remote_boost)
        const auto remoteSettings = tools3000::core::RemoteMasterEngine::instance().getSettings();
        const bool remoteEnabled = ConfigManager::instance().has("/plugins/remote_boost/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/remote_boost/enabled", remoteSettings.enabled)
            : (ConfigManager::instance().has("/plugins/remote/enabled")
                ? ConfigManager::instance().get<bool>("/plugins/remote/enabled", remoteSettings.enabled)
                : remoteSettings.enabled);
        plugins.push_back({
            {"id", "remote_boost"},
            {"name", "远程协助增强"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000.exe"},
            {"abiVersion", 1},
            {"capabilities", {"remote-tunnel", "hotkey-passthrough", "ime-sanitizer"}},
            {"permissions", {"low-level-keyboard-hook", "window-event-hook", "input-synthesis"}},
            {"executionModel", "trusted-native-in-process"},
            {"enabled", remoteEnabled},
            {"active", remoteEnabled},
            {"restartRequired", false},
            {"state", remoteEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("remote_boost");

        // 内置独立模块：Picasa 图片查看器 (Rust 复刻轻量版，默认关闭，开启自动关联全部支持图片格式)
        reconcilePicasaViewerEnabledFromRegistry();
        const auto picasaExePath = getPicasaViewerExePath();
        const bool picasaInstalled = isSafePicasaViewerBinary(picasaExePath);
        const bool picasaEnabled = picasaInstalled && getConfiguredPicasaViewerEnabled();
        plugins.push_back({
            {"id", "picasa_viewer"},
            {"name", "Picasa 图片查看器"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000_Picasa_Viewer.exe"},
            {"abiVersion", 1},
            {"capabilities", {"image-viewer", "file-associations", "slideshow", "high-dpi-d2d"}},
            {"permissions", {"hkcu-file-associations"}},
            {"executionModel", "standalone-rust-process"},
            {"enabled", picasaEnabled},
            {"active", picasaEnabled},
            {"restartRequired", false},
            {"state", !picasaInstalled ? "unavailable" : (picasaEnabled ? "running" : "disabled")},
            {"error", picasaInstalled ? "" : "Tools3000_Picasa_Viewer.exe not found"},
            {"isExtension", false}
        });
        existingIds.insert("picasa_viewer");

        // 内置核心模块：持久化剪贴板历史 (clipboard，Rust 持久化内核 + Win32 事件监听)
        const bool clipboardEnabled = ConfigManager::instance().has("/plugins/clipboard/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/clipboard/enabled", true)
            : ConfigManager::instance().get<bool>("/clipboard/enabled", true);
        plugins.push_back({
            {"id", "clipboard"},
            {"name", "剪贴板历史"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000.exe"},
            {"abiVersion", 1},
            {"capabilities", {"persistent-history", "instant-search", "image-dedup", "privacy-filter"}},
            {"permissions", {"clipboard-listener", "input-synthesis"}},
            {"executionModel", "trusted-native-in-process"},
            {"enabled", clipboardEnabled},
            {"active", clipboardEnabled},
            {"restartRequired", false},
            {"state", clipboardEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("clipboard");

        // 内置一级模块：系统级文本扩展器 (text_expander，默认开启，关闭时零钩子零内存)
        const bool textExpanderEnabled = ConfigManager::instance().has("/plugins/text_expander/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/text_expander/enabled", true)
            : ConfigManager::instance().get<bool>("/textExpander/enabled", true);
        plugins.push_back({
            {"id", "text_expander"},
            {"name", "Text Expander"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000.exe"},
            {"abiVersion", 1},
            {"capabilities", {"phrase-expansion", "dynamic-macros", "privacy-guard", "zero-idle-when-off"}},
            {"permissions", {"keyboard-hook", "input-synthesis"}},
            {"executionModel", "trusted-native-in-process"},
            {"enabled", textExpanderEnabled},
            {"active", textExpanderEnabled},
            {"restartRequired", false},
            {"state", textExpanderEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("text_expander");

        // 内置零常驻模块：文件占用解锁 (file_locksmith，模块启用态独立于资源管理器右键菜单开关，0 后台常驻内存)
        bool locksmithShiftOnly = false;
        const bool locksmithMenuRegistered =
            FileLocksmithEngine::isExplorerContextMenuRegistered(&locksmithShiftOnly);
        const auto& locksmithCfg = ConfigManager::instance();
        const bool locksmithEnabled = locksmithCfg.has("/plugins/file_locksmith/enabled")
            ? locksmithCfg.get<bool>("/plugins/file_locksmith/enabled", false)
            : (locksmithCfg.has("/general/shellMenuLocksmithEnabled")
                ? locksmithCfg.get<bool>("/general/shellMenuLocksmithEnabled", false)
                : locksmithMenuRegistered);
        plugins.push_back({
            {"id", "file_locksmith"},
            {"name", "文件占用解锁"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000.exe"},
            {"abiVersion", 1},
            {"capabilities", {"context-menu", "lock-inspector", "safe-unlock", "zero-resident"}},
            {"permissions", {"hkcu-context-menu"}},
            {"executionModel", "trusted-native-in-process"},
            {"enabled", locksmithEnabled},
            {"active", locksmithEnabled},
            {"restartRequired", false},
            {"state", locksmithEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("file_locksmith");

        // 内置核心模块：空格快速预览 (quick_look，默认关闭，关闭后底层钩子 0ms 原生放行空格键，与第三方预览工具零冲突)
        const bool quickLookEnabled = ConfigManager::instance().has("/plugins/quick_look/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/quick_look/enabled", false)
            : ConfigManager::instance().get<bool>("/quicklook/enabled", false);
        plugins.push_back({
            {"id", "quick_look"},
            {"name", "空格快速预览"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000.exe"},
            {"abiVersion", 1},
            {"capabilities", {"spacebar-preview", "file-preview", "zero-idle-when-off"}},
            {"permissions", {"low-level-keyboard-hook"}},
            {"executionModel", "trusted-native-in-process"},
            {"enabled", quickLookEnabled},
            {"active", quickLookEnabled},
            {"restartRequired", false},
            {"state", quickLookEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("quick_look");

        // 内置独立模块：纯 Rust 窗口管理套件 (window_manager，出厂默认关闭，0 进程 0 占用)
        // 注意：active 表示模块在本次运行中已启用并激活可进入设置配置；子进程是否按需拉起由
        // windowManager.getSettings().running 单独表达，避免总开关开启但子功能全关时隐藏设置页形成死锁。
        const bool wkInstalled = WindowKitController::instance().isBinaryInstalled();
        const bool wkEnabled = wkInstalled && (ConfigManager::instance().has("/plugins/window_manager/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/window_manager/enabled", false)
            : ConfigManager::instance().get<bool>("/windowManager/enabled", false));
        plugins.push_back({
            {"id", "window_manager"},
            {"name", "窗口管理"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000_WindowKit.exe"},
            {"abiVersion", 1},
            {"capabilities", {"snap-zones", "workspaces", "quick-switch", "always-on-top", "opacity", "alt-drag", "focus-border", "multi-monitor"}},
            {"permissions", {"window-management", "low-level-hooks-on-demand"}},
            {"executionModel", "standalone-rust-process"},
            {"enabled", wkEnabled},
            {"active", wkEnabled},
            {"restartRequired", false},
            {"state", !wkInstalled ? "unavailable" : (wkEnabled ? "running" : "disabled")},
            {"error", wkInstalled ? "" : "Tools3000_WindowKit.exe not found"},
            {"isExtension", false}
        });
        existingIds.insert("window_manager");

        // 内置核心模块：统一键盘映射与分应用改键 (纯 Rust 零分配状态机，默认关闭 <1ns 短路)
        const bool keyboardRemapperEnabled = ConfigManager::instance().has("/plugins/keyboard_remapper/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/keyboard_remapper/enabled", false)
            : ConfigManager::instance().get<bool>("/keyboardRemapper/enabled", false);
        plugins.push_back({
            {"id", "keyboard_remapper"},
            {"name", "键盘映射"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000.exe"},
            {"abiVersion", 1},
            {"capabilities", {"key-remap", "shortcut-remap", "program-launcher", "caps-leader-layer", "per-app-remap", "zero-idle-when-off"}},
            {"permissions", {"low-level-keyboard-hook", "input-synthesis"}},
            {"executionModel", "trusted-native-in-process"},
            {"enabled", keyboardRemapperEnabled},
            {"active", keyboardRemapperEnabled},
            {"restartRequired", false},
            {"state", keyboardRemapperEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("keyboard_remapper");

        // 内置核心模块：待办清单 (todo，纯 Rust WAL 本地事务引擎 + Microsoft To Do 无损导入，默认开启)
        const bool todoEnabled = ConfigManager::instance().has("/plugins/todo/enabled")
            ? ConfigManager::instance().get<bool>("/plugins/todo/enabled", true)
            : ConfigManager::instance().get<bool>("/todo/enabled", true);
        plugins.push_back({
            {"id", "todo"},
            {"name", "待办清单"},
            {"version", tools3000::version::string()},
            {"fileName", "Tools3000_GpuiHost.exe"},
            {"abiVersion", 1},
            {"capabilities", {"my-day", "smart-lists", "recurrence", "microsoft-todo-import", "local-wal"}},
            {"permissions", {"local-storage", "global-hotkey"}},
            {"executionModel", "standalone-rust-process"},
            {"enabled", todoEnabled},
            {"active", todoEnabled},
            {"restartRequired", false},
            {"state", todoEnabled ? "running" : "disabled"},
            {"error", ""},
            {"isExtension", false}
        });
        existingIds.insert("todo");
        return plugins;
    });

    registerHandler("plugins.setEnabled", [](const json& params) -> json {
        if (!params.is_object() || !params.contains("id") || !params["id"].is_string() ||
            !params.contains("enabled") || !params["enabled"].is_boolean()) {
            return {{"success", false}, {"error", "id and enabled are required"}};
        }
        const std::string id = params["id"].get<std::string>();
        const bool enabled = params["enabled"].get<bool>();

        if (id == "spotlight") {
            ConfigManager::instance().set<bool>("/spotlight/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/spotlight/enabled", enabled);
            EventBus::instance().publish(SpotlightStateChangedEvent{enabled});
            MessageBridge::instance().pushEvent("spotlight:stateChanged", {{"enabled", enabled}});
            MessageBridge::instance().pushEvent("plugins:changed", {{"id", "spotlight"}, {"enabled", enabled}});
            releasePluginResourcesAndTrim();
            return {{"success", true}, {"restartRequired", false}};
        }

        if (id == "clipboard") {
            ConfigManager::instance().set<bool>("/clipboard/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/clipboard/enabled", enabled);
            EventBus::instance().publish(ClipboardStateChangedEvent{enabled});
            MessageBridge::instance().pushEvent("clipboard:stateChanged", {{"enabled", enabled}});
            MessageBridge::instance().pushEvent("plugins:changed", {{"id", "clipboard"}, {"enabled", enabled}});
            releasePluginResourcesAndTrim();
            return {{"success", true}, {"restartRequired", false}};
        }

        if (id == "quick_look" || id == "quicklook") {
            ConfigManager::instance().set<bool>("/quicklook/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/quick_look/enabled", enabled);
            EventBus::instance().publish(QuickLookStateChangedEvent{enabled});
            MessageBridge::instance().pushEvent("quicklook:stateChanged", {{"enabled", enabled}});
            MessageBridge::instance().pushEvent("plugins:changed", {{"id", "quick_look"}, {"enabled", enabled}});
            releasePluginResourcesAndTrim();
            return {{"success", true}, {"restartRequired", false}};
        }

        if (id == "text_expander" || id == "textexpander") {
            ConfigManager::instance().set<bool>("/textExpander/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/text_expander/enabled", enabled);
            if (MessageBridge::instance().hasHandler("textExpander.updateSettings")) {
                MessageBridge::instance().invokeHandler("textExpander.updateSettings", {{"enabled", enabled}});
            } else {
                MessageBridge::instance().pushEvent("textExpander:stateChanged", {{"enabled", enabled}});
                MessageBridge::instance().pushEvent("plugins:changed", {{"id", "text_expander"}, {"enabled", enabled}});
            }
            releasePluginResourcesAndTrim();
            return {{"success", true}, {"restartRequired", false}};
        }

        if (id == "window_manager" || id == "windowmanager") {
            std::string error;
            const bool success = WindowKitController::instance().setMasterEnabled(enabled, error);
            if (success) {
                releasePluginResourcesAndTrim();
            }
            return {
                {"success", success},
                {"restartRequired", false},
                {"error", error}
            };
        }

        if (id == "keyboard_remapper" || id == "keyboardremapper") {
            ConfigManager::instance().set<bool>("/keyboardRemapper/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/keyboard_remapper/enabled", enabled);
            if (MessageBridge::instance().hasHandler("keyboardRemapper.updateSettings")) {
                MessageBridge::instance().invokeHandler("keyboardRemapper.updateSettings", {{"enabled", enabled}});
            } else {
                MessageBridge::instance().pushEvent("keyboardRemapper:stateChanged", {{"enabled", enabled}});
                MessageBridge::instance().pushEvent("plugins:changed", {{"id", "keyboard_remapper"}, {"enabled", enabled}});
            }
            releasePluginResourcesAndTrim();
            return {{"success", true}, {"restartRequired", false}};
        }

        if (id == "todo" || id == "todo_list" || id == "todolist") {
            ConfigManager::instance().set<bool>("/todo/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/todo/enabled", enabled);
            MessageBridge::instance().pushEvent("todo:stateChanged", {{"enabled", enabled}});
            MessageBridge::instance().pushEvent("plugins:changed", {{"id", "todo"}, {"enabled", enabled}});
            releasePluginResourcesAndTrim();
            return {{"success", true}, {"restartRequired", false}};
        }

        if (id == "remote_boost" || id == "remote") {
            auto s = tools3000::core::RemoteMasterEngine::instance().getSettings();
            s.enabled = enabled;
            tools3000::core::RemoteMasterEngine::instance().updateSettings(s);
            ConfigManager::instance().set<bool>("/plugins/remote_boost/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/remote/enabled", enabled);
            MessageBridge::instance().pushEvent("remote:stateChanged", {{"enabled", enabled}});
            MessageBridge::instance().pushEvent("plugins:changed", {{"id", "remote_boost"}, {"enabled", enabled}});
            releasePluginResourcesAndTrim();
            return {{"success", true}, {"restartRequired", false}};
        }

        if (id == "file_locksmith" || id == "filelocksmith") {
            auto& cfg = ConfigManager::instance();
            bool regShiftOnly = false;
            const bool wasRegistered = FileLocksmithEngine::isExplorerContextMenuRegistered(&regShiftOnly);
            const bool shiftOnly = wasRegistered
                ? regShiftOnly
                : cfg.get<bool>("/general/shellMenuShiftOnly", true);
            cfg.set<bool>("/general/shellMenuLocksmithEnabled", enabled);
            cfg.set<bool>("/plugins/file_locksmith/enabled", enabled);
            const std::wstring verbLabel = tools3000::core::trW(
                L"使用 Tools3000 查看文件占用/解锁",
                L"Inspect File Locks with Tools3000");
            const bool ok = FileLocksmithEngine::syncExplorerContextMenu(
                enabled, shiftOnly, WinUtils::getExePath().wstring(), verbLabel);
            if (ok) {
                MessageBridge::instance().pushEvent("fileLocksmith:stateChanged", {
                    {"enabled", enabled},
                    {"shiftOnly", shiftOnly}
                });
                MessageBridge::instance().pushEvent("plugins:changed", {
                    {"id", "file_locksmith"},
                    {"enabled", enabled}
                });
            }
            return {{"success", ok}, {"restartRequired", false}};
        }

        if (id == "picasa_viewer" || id == "picasaviewer") {
            std::string error;
            const bool success = applyPicasaViewerEnabledState(enabled, error);
            if (success) {
                releasePluginResourcesAndTrim();
            }
            return {
                {"success", success},
                {"restartRequired", false},
                {"error", error},
                {"status", buildPicasaViewerStatusJson()}
            };
        }

        if (id == "dialogenhancer" || id == "dialog_enhancer") {
            const std::string normalizedId = "dialogenhancer";
            ConfigManager::instance().set<bool>("/dialog/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/dialogenhancer/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/dialog_enhancer/enabled", enabled);

            if (MessageBridge::instance().hasHandler("dialog.updateConfig")) {
                MessageBridge::instance().invokeHandler("dialog.updateConfig", {{"enabled", enabled}});
            } else {
                auto& cfg = ConfigManager::instance();
                const bool quickSwitchOn = enabled && cfg.get<bool>("/dialog/quickSwitch", true);
                const bool inlineSearchOn = enabled && cfg.get<bool>("/dialog/inlineSearchEnabled", true);
                HotkeyManager::instance().setHotkeyFeatureEnabled("Dialog Quick Jump", quickSwitchOn);
                HotkeyManager::instance().setHotkeyFeatureEnabled("Dialog Inline Search", inlineSearchOn);
            }

            bool restartRequired = false;
            std::string error;
            const bool success = PluginManager::instance().setPluginEnabled(
                normalizedId, enabled, restartRequired, error);
            if (success) {
                MessageBridge::instance().pushEvent("dialog:configChanged", {{"enabled", enabled}});
                MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", normalizedId}, {"enabled", enabled}});
                MessageBridge::instance().pushEvent("plugins:changed", {{"id", normalizedId}, {"enabled", enabled}});
                releasePluginResourcesAndTrim();
            }
            return {
                {"success", success},
                {"restartRequired", restartRequired},
                {"error", error}
            };
        }

        if (id == "keycast") {
            ConfigManager::instance().set<bool>("/keycast/enabled", enabled);
            ConfigManager::instance().set<bool>("/general/keycastEnabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/keycast/enabled", enabled);

            if (MessageBridge::instance().hasHandler("keycast.updateSettings")) {
                MessageBridge::instance().invokeHandler("keycast.updateSettings", {{"enabled", enabled}});
            }

            bool restartRequired = false;
            std::string error;
            const bool success = PluginManager::instance().setPluginEnabled(
                id, enabled, restartRequired, error);
            if (success) {
                MessageBridge::instance().pushEvent("keycast:configChanged", {{"enabled", enabled}});
                MessageBridge::instance().pushEvent("plugins:changed", {{"id", "keycast"}, {"enabled", enabled}});
                releasePluginResourcesAndTrim();
            }
            return {
                {"success", success},
                {"restartRequired", restartRequired},
                {"error", error}
            };
        }

        if (id == "gesture") {
            ConfigManager::instance().set<bool>("/gesture/enabled", enabled);
            ConfigManager::instance().set<bool>("/gesture/paused", false);
            ConfigManager::instance().set<bool>("/plugins/gesture/enabled", enabled);
            if (MessageBridge::instance().hasHandler("gesture.updateSettings")) {
                MessageBridge::instance().invokeHandler("gesture.updateSettings", {{"enabled", enabled}});
            }
            // 主功能开关关闭时同步物理卸下并从快捷键一览表隐藏「暂停鼠标手势」；
            // 仅绑定主开关，绝不与「临时暂停手势」挂钩，防止用户按暂停热键后无法再按一次恢复。
            HotkeyManager::instance().setHotkeyFeatureEnabled("Pause Gestures", enabled);
            bool restartRequired = false;
            std::string error;
            const bool success = PluginManager::instance().setPluginEnabled(
                id, enabled, restartRequired, error);
            if (success) {
                MessageBridge::instance().pushEvent("gesture.stateChanged", {{"enabled", enabled}, {"paused", false}, {"active", enabled}});
                MessageBridge::instance().pushEvent("gesture:stateChanged", {{"enabled", enabled}, {"paused", false}, {"active", enabled}});
                MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", "gesture"}, {"enabled", enabled}});
                MessageBridge::instance().pushEvent("plugins:changed", {{"id", "gesture"}, {"enabled", enabled}});
                releasePluginResourcesAndTrim();
            }
            return {
                {"success", success},
                {"restartRequired", restartRequired},
                {"error", error}
            };
        }

        if (id == "search") {
            ConfigManager::instance().set<bool>("/search/enabled", enabled);
            ConfigManager::instance().set<bool>("/plugins/search/enabled", enabled);
            HotkeyManager::instance().setHotkeyFeatureEnabled("Toggle Search", enabled);
            HotkeyManager::instance().setHotkeyFeatureEnabled("Search In Current Folder", enabled);
            EventBus::instance().publish(SearchStateChangedEvent{enabled});
            bool restartRequired = false;
            std::string error;
            const bool success = PluginManager::instance().setPluginEnabled(
                id, enabled, restartRequired, error);
            MessageBridge::instance().pushEvent("search:stateChanged", {{"enabled", enabled}});
            MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", "search"}, {"enabled", enabled}});
            MessageBridge::instance().pushEvent("plugins:changed", {{"id", "search"}, {"enabled", enabled}});
            if (success) {
                releasePluginResourcesAndTrim();
            }
            return {
                {"success", success},
                {"restartRequired", restartRequired},
                {"error", error}
            };
        }

        if (id == "capture") {
            static const std::vector<std::string> kCaptureFeatureHotkeys = {
                "Screenshot",
                "Repeat Last Capture",
                "Record",
                "Record Pause",
                "Record Snapshot",
                "OCR",
                "Pin Toggle",
                "Pin Paste",
                "Pin Hide All",
                "Pin Arrange",
                "Mute System Audio",
                "Mute Microphone",
                "Translate Selection",
            };
            HotkeyManager::instance().setHotkeysFeatureEnabled(kCaptureFeatureHotkeys, enabled);
        }

        bool restartRequired = false;
        std::string error;
        const bool success = PluginManager::instance().setPluginEnabled(
            id, enabled, restartRequired, error);
        if (success) {
            if (id == "capture") {
                MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", "capture"}, {"enabled", enabled}});
            }
            MessageBridge::instance().pushEvent("plugins:changed", {{"id", id}, {"enabled", enabled}});
            releasePluginResourcesAndTrim();
        }
        return {
            {"success", success},
            {"restartRequired", restartRequired},
            {"error", error}
        };
    });

    registerHandler("config.get", [](const json& params) -> json {
        std::string key = params.value("key", "");
        if (key.empty() || key.front() != '/') {
            throw std::invalid_argument("key must be a JSON pointer beginning with '/'");
        }
        auto& config = ConfigManager::instance();
        if (config.has(key)) return config.get<json>(key);
        return nullptr;
    });
    registerHandler("config.set", [](const json& params) -> json {
        std::string key = params.value("key", "");
        if (key.empty() || key.front() != '/') {
            throw std::invalid_argument("key must be a JSON pointer beginning with '/'");
        }
        json value = params.value("value", json{});
        const bool saved = ConfigManager::instance().set(key, value);
        return {{"success", saved}, {"error", saved ? "" : "failed to persist config"}};
    });

    registerHandler("stats.getToday", [](const json&) -> json {
        return StatsManager::instance().getTodayStats().toJson();
    });
    registerHandler("stats.getHistory", [](const json& params) -> json {
        int days = std::clamp(params.value("days", 7), 1, 366);
        return StatsManager::instance().getHistory(days);
    });
    registerHandler("stats.getTotal", [](const json&) -> json {
        return StatsManager::instance().getTotalStats();
    });
    registerHandler("stats.clearToday", [](const json&) -> json {
        StatsManager::instance().clearToday();
        return {{"success", true}};
    });
    registerHandler("stats.getKeyboardLockStates", [](const json&) -> json {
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
    registerHandler("perf.getResourceProfile", [](const json&) -> json {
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
                {"ocrWorkerIdleExitSec", b.ocrWorkerIdleSeconds},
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
                {"gpuiMemoryPolicy", ConfigManager::instance().get<std::string>("/general/gpuiMemoryPolicy", defaultGpuiMemoryPolicyId(snap.budgets.memoryTier))},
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

    registerHandler("perf.getMetrics", [](const json&) -> json {
        return PerformanceMonitor::instance().getMetrics().toJson();
    });
    registerHandler("perf.trimMemory", [](const json&) -> json {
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
    registerHandler("config.export", [](const json& params) -> json {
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
    registerHandler("config.import", [](const json& params) -> json {
        std::string path = params.value("path", "");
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
        bool ok = ConfigManager::instance().importFrom(WinUtils::utf8ToWstring(path));
        if (ok) {
            WinUtils::setFullscreenPolicyMode(WinUtils::parseFullscreenPolicyMode(
                ConfigManager::instance().get<std::string>("/general/fullscreenMode", "smart")));
            syncRuntimeSettingsFromConfig("import");
            syncFullscreenRuntimeState();
        }
        return {{"success", ok}};
    });
    registerHandler("config.reset", [](const json&) -> json {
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

        const bool reset = cfg.reset();
        if (reset) {
            if (preservedFirstSeen > 0) cfg.set<int64_t>("/app/firstSeenUnix", preservedFirstSeen);
            if (!preservedPingDay.empty()) cfg.set<std::string>("/update/lastPingDay", preservedPingDay);
            if (!preservedPingWeek.empty()) cfg.set<std::string>("/update/lastPingWeek", preservedPingWeek);
            if (!preservedPingMonth.empty()) cfg.set<std::string>("/update/lastPingMonth", preservedPingMonth);
            if (!preservedEnvMonth.empty()) cfg.set<std::string>("/update/lastEnvPingMonth", preservedEnvMonth);
            if (!preservedModMonth.empty()) cfg.set<std::string>("/update/lastModPingMonth", preservedModMonth);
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
    registerHandler("hotkey.getAll", [](const json&) -> json {
        json hotkeys = json::array();
        for (const auto& entry : HotkeyManager::instance().getAllHotkeys()) {
            hotkeys.push_back({
                {"name", entry.name},
                {"shortcut", entry.def.toString()},
                {"registered", entry.registered},
                {"armed", entry.armed},
                {"scope", entry.scope},
                {"suspendedByApp", entry.suspendedByApp},
                {"excludedApps", entry.excludedApps},
                {"conflict", entry.conflict},
                {"conflictType", entry.conflictType},
                {"conflictWith", entry.conflictWith}
            });
        }
        auto hotkeyPriorityRank = [](std::string_view name) noexcept -> int {
            static constexpr std::array<std::string_view, 28> kPriorityOrder = {
                "Screenshot",
                "Repeat Last Capture",
                "Quick Fullscreen Capture",
                "Quick Window Capture",
                "Toggle Clipboard",
                "Toggle Search",
                "Search In Current Folder",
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
    });
    registerHandler("hotkey.rebind", [](const json& params) -> json {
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
                if (!previous->def.isEmpty()) manager.rebindHotkey(name, previous->def);
                return {{"success", false}, {"error", "failed to persist hotkey"},
                        {"name", name}, {"shortcut", previous->def.toString()}};
            }
            syncDomainHotkeyMirror(name, "");
            return {{"success", true}, {"name", name}, {"shortcut", ""}};
        }
        const auto parsed = HotkeyDef::fromString(text);
        if (!parsed) return {{"success", false}, {"error", "invalid hotkey"}};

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
        if (safety == HotkeySafetyLevel::DangerousCommon && !allowDangerousCommon) {
            return {
                {"success", false},
                {"error", "dangerous_common_hotkey"},
                {"safetyLevel", "dangerous_common"},
                {"hotkey", text},
                {"name", name},
                {"shortcut", previous->def.toString()}
            };
        }

        // 所有热键统一前置执行内部与外部冲突校验并返回结构化 conflictType / conflictWith
        const auto preConflict = manager.checkConflict(*parsed, name);
        if (preConflict.hasConflict) {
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
        if (!manager.rebindHotkey(name, *parsed)) {
            auto conflictInfo = manager.checkConflict(*parsed, name);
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
            const bool rolledBack = previous->def.isEmpty()
                ? manager.clearHotkey(name)
                : manager.rebindHotkey(name, previous->def);
            if (!rolledBack) {
                LOG_ERROR("快捷键持久化失败且运行时回滚失败: name={}", name);
            }
            return {{"success", false}, {"error", "failed to persist hotkey"},
                    {"name", name}, {"shortcut", previous->def.toString()}};
        }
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
        if (!hotkeyStr.empty()) {
            MessageBridge::instance().pushEvent("hotkey:nativeKeyCaptured", {{"hotkey", hotkeyStr}});
        }
    });
    registerHandler("hotkey.setPaused", [](const json& params) -> json {
        const bool paused = params.value("paused", false);
        const bool nativeCapture = paused && params.value("nativeCapture", false);
        const bool allowSystemCombos = nativeCapture && params.value("allowSystemCombos", false);
        HotkeyManager::instance().setPaused(paused);
        KeyboardHook::instance().setNativeCaptureActive(nativeCapture, allowSystemCombos);
        return {
            {"success", true},
            {"paused", paused},
            {"nativeCapture", nativeCapture},
            {"allowSystemCombos", allowSystemCombos}
        };
    });
    registerHandler("hotkey.getExclusions", [](const json&) -> json {
        auto& manager = HotkeyManager::instance();
        json perHotkey = json::object();
        for (const auto& [name, apps] : manager.getAllPerHotkeyExcludedApps()) {
            perHotkey[name] = apps;
        }
        return {
            {"global", manager.getGlobalExcludedApps()},
            {"perHotkey", perHotkey}
        };
    });
    registerHandler("hotkey.setGlobalExclusions", [](const json& params) -> json {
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
    registerHandler("hotkey.setHotkeyExclusions", [](const json& params) -> json {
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
    registerHandler("general.getSettings", [](const json&) -> json {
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
        return {
            {"autoStart", autoStart},
            {"runAsAdmin", config.get<bool>("/general/runAsAdmin", true)},
            {"elevated", WinUtils::isCurrentProcessElevated()},
            {"minimizeToTray", config.get<bool>("/general/minimizeToTray", true)},
            {"checkUpdates", config.get<bool>("/general/checkUpdates", true)},
            {"autoDownloadUpdates", config.get<bool>("/general/autoDownloadUpdates", true)},
            {"anonymousUpdatePing", config.get<bool>("/general/anonymousUpdatePing", true)},
            {"showChangelogOnUpdate", config.get<bool>("/general/showChangelogOnUpdate", true)},
            {"autoReleaseSettingsMemory", config.get<bool>("/general/autoReleaseSettingsMemory", true)},
            {"gpuiMemoryPolicy", config.get<std::string>("/general/gpuiMemoryPolicy", currentDefaultGpuiMemoryPolicyId())},
            {"fullscreenMode", WinUtils::fullscreenPolicyModeToString(parsedFullscreenMode)},
            {"keycastEnabled", config.get<bool>("/general/keycastEnabled", true)},
            {"showOnboarding", config.get<bool>("/general/showOnboarding", false)},
            {"isPortableMode", WinUtils::isPortableMode()},
            {"dataDirectory", WinUtils::wstringToUtf8(WinUtils::getAppDataDirectory().wstring())},
            {"language", config.get<std::string>("/general/language", "auto")},
            {"systemLanguage", UiI18n::getSystemLanguageTag()},
            {"rawSystemLanguage", UiI18n::getRawSystemLocaleTag()},
            {"resolvedLanguage", UiI18n::getEffectiveLanguageTag()},
            {"activeCustomPackId", UiI18n::getActiveCustomPackId()},
            {"isRtl", UiI18n::isEffectiveLanguageRtl()},
            {"fontFamily", config.get<std::string>("/general/fontFamily", "auto")},
            {"logLevel", config.get<std::string>("/general/logLevel", tools3000::core::Logger::kDefaultLogLevel)},
            {"logRetentionDays", config.get<uint32_t>("/general/logRetentionDays", 7)},
            {"theme", config.get<std::string>("/general/theme", "system")},
            {"dark", NativeThemePalette::isEffectiveDarkMode()},
            {"accentColor", config.get<std::string>("/general/accentColor", "blue")},
            {"surfaceMaterial", config.get<std::string>("/general/surfaceMaterial", "mica")},
            {"trayIconTheme", config.get<std::string>("/general/trayIconTheme", "system")},
            {"trayLeftClickAction", normalizeTrayLeftClickAction(config.get<std::string>("/general/trayLeftClickAction", std::string(kDefaultTrayLeftClickAction)))},
            {"trayLeftClickFeature", normalizeTrayLeftClickFeature(config.get<std::string>("/general/trayLeftClickFeature", std::string(kDefaultTrayLeftClickFeature)))},
        };
    });
    registerHandler("general.getFileManagerConfig", [](const json& params) -> json {
        const bool forceRefresh = params.is_object() && params.value("forceRefresh", false);
        return FileManagerLauncher::getConfigAndDetectedJson(forceRefresh);
    });
    registerHandler("general.getPrivacyPingPreview", [](const json&) -> json {
        const auto parsed = json::parse(
            UpdateChecker::instance().getPrivacyPingPreviewJsonString(), nullptr, false);
        if (parsed.is_discarded() || !parsed.is_object()) {
            return {{"success", false}};
        }
        return parsed;
    });
    registerHandler("general.updateFileManagerConfig", [](const json& params) -> json {
        return FileManagerLauncher::updateConfigFromJson(params);
    });
    registerHandler("general.browseFileManagerExe", [](const json&) -> json {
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
    registerHandler("general.testFileManager", [](const json&) -> json {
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
    registerHandler("autoStart.set", [](const json& params) -> json {
        bool enabled = params.value("enabled", params.value("autoStart", false));
        bool success = setAutoStart(enabled);
        if (success) {
            ConfigManager::instance().set("/general/autoStart", enabled);
        }
        return {{"success", success}, {"enabled", enabled}};
    });
    registerHandler("autoStart.get", [](const json&) -> json {
        return {{"enabled", getCachedAutoStart()}};
    });
    registerHandler("general.updateSettings", [](const json& params) -> json {
        static const std::unordered_set<std::string> boolKeys = {
            "autoStart", "runAsAdmin", "minimizeToTray", "checkUpdates", "autoDownloadUpdates", "anonymousUpdatePing", "showChangelogOnUpdate", "autoReleaseSettingsMemory", "keycastEnabled", "showOnboarding"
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
            "elevated", "isPortableMode", "dataDirectory", "activeCustomPackId", "isRtl",
            "systemLanguage", "rawSystemLanguage", "resolvedLanguage"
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
            if (key == "language" && (!value.is_string() ||
                value.get<std::string>().empty() ||
                !UiI18n::isSupportedLanguageSetting(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid language"}};
            }
            if (key == "fontFamily" && (!value.is_string() ||
                !fontFamilies.contains(value.get<std::string>()))) {
                return {{"success", false}, {"error", "invalid font family"}};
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
            if (!boolKeys.contains(key) && key != "theme" && key != "accentColor" && key != "surfaceMaterial" && key != "gpuiMemoryPolicy" && key != "logLevel" && key != "language" && key != "fontFamily" && key != "trayIconTheme" && key != "trayLeftClickAction" && key != "trayLeftClickFeature" && key != "logRetentionDays" && key != "fullscreenMode") {
                return {{"success", false}, {"error", "unsupported setting: " + key}};
            }
            if (key == "accentColor" && value.is_string()) {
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
        }
        if (sanitizedPatch.contains("logLevel")) applyLogLevel(sanitizedPatch["logLevel"].get<std::string>());
        if (sanitizedPatch.contains("logRetentionDays")) {
            Logger::setRetentionDays(sanitizedPatch["logRetentionDays"].get<uint32_t>());
        }
        if (sanitizedPatch.contains("theme") || sanitizedPatch.contains("accentColor") ||
            sanitizedPatch.contains("surfaceMaterial") ||
            sanitizedPatch.contains("trayIconTheme") || sanitizedPatch.contains("fontFamily")) {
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
            sanitizedPatch.contains("fontFamily")) {
            // 实时同步主题、动态强调色、表面材质与界面语种至全部原生引擎，确保毫秒级联动
            broadcastAppearanceChangedEvent(true);
        }
        if (sanitizedPatch.contains("checkUpdates") || sanitizedPatch.contains("autoDownloadUpdates")) {
            UpdateChecker::instance().onSettingsChanged(
                config.get<bool>("/general/checkUpdates", true),
                config.get<bool>("/general/autoDownloadUpdates", true));
        }
        return {{"success", true}};
    });

    // ── 空格快速预览第三方文件管理器 / 桌面整理适配配置 (OCP 策略开关) ────
    registerHandler("quicklook.getSettings", [](const json&) -> json {
        auto& cfg = ConfigManager::instance();
        const bool tc = cfg.get<bool>("/quickLook/adapters/totalCommander", true);
        const bool coodesker = cfg.get<bool>("/quickLook/adapters/coodesker", true);
        const bool oneCommander = cfg.get<bool>("/quickLook/adapters/oneCommander", true);
        const bool arke = cfg.get<bool>("/quickLook/adapters/arke", true);
        return {
            {"success", true},
            {"adapters", {
                {"totalCommander", tc},
                {"coodesker", coodesker},
                {"oneCommander", oneCommander},
                {"arke", arke},
            }}
        };
    });
    registerHandler("quicklook.updateSettings", [](const json& params) -> json {
        if (!params.is_object()) {
            return {{"success", false}, {"error", "invalid quicklook settings"}};
        }
        auto& cfg = ConfigManager::instance();
        const json& src = (params.contains("adapters") && params["adapters"].is_object())
            ? params["adapters"]
            : params;
        QuickLookAdapterSettings next = QuickLookSelectionRegistry::instance().getAdapterSettings();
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
        QuickLookSelectionRegistry::instance().setAdapterSettings(next);
        return {
            {"success", true},
            {"adapters", {
                {"totalCommander", next.totalCommander},
                {"coodesker", next.coodesker},
                {"oneCommander", next.oneCommander},
                {"arke", next.arke},
            }}
        };
    });

    // ── 自定义单文件语言包 (*.t3klang.json) 导出 / 校验 / 导入 / 热覆盖 ────
    registerAsyncHostHandler("i18n.listCustomPacks", [](const json&) -> json {
        const auto dir = UiI18n::getCustomLanguagePackDirectory();
        const std::string activeId = UiI18n::getActiveCustomPackId();
        const auto packs = UiI18n::listCustomLanguagePacks();
        json arr = json::array();
        for (const auto& pack : packs) {
            arr.push_back(customPackSummaryToJson(pack, activeId));
        }
        return {
            {"success", true},
            {"directory", WinUtils::pathToUtf8(dir)},
            {"activeCustomPackId", activeId},
            {"packs", std::move(arr)},
        };
    });

    registerAsyncHostHandler("i18n.getCustomPackPayload", [](const json& params) -> json {
        std::string targetId = params.is_object() ? params.value("id", "") : "";
        if (targetId.empty()) {
            targetId = UiI18n::getActiveCustomPackId();
        }
        if (targetId.empty()) {
            return {
                {"success", true},
                {"found", false},
                {"id", ""},
                {"meta", nullptr},
                {"ui", json::object()},
            };
        }
        if (!UiI18n::isValidCustomPackId(targetId)) {
            return {
                {"success", false},
                {"found", false},
                {"error", "invalid custom pack id"},
            };
        }

        CustomLanguagePackMeta meta{};
        std::string uiJsonStr;
        bool isOfficialOverride = false;
        std::string officialTag;
        if (!UiI18n::loadCustomLanguagePackUiPayload(
                targetId, meta, uiJsonStr, isOfficialOverride, officialTag)) {
            return {
                {"success", true},
                {"found", false},
                {"id", targetId},
                {"meta", nullptr},
                {"ui", json::object()},
            };
        }

        json uiObj = json::parse(uiJsonStr, nullptr, false);
        if (uiObj.is_discarded() || !uiObj.is_object()) {
            uiObj = json::object();
        }
        const auto packPath = UiI18n::resolveCustomPackFilePath(meta.id);
        std::error_code szEc;
        const uint64_t fileSizeBytes = (!packPath.empty() && std::filesystem::is_regular_file(packPath, szEc))
            ? std::filesystem::file_size(packPath, szEc)
            : 0u;
        const std::size_t uiCount = countUiEntriesInJson(uiObj);
        const std::size_t nativeCount = UiI18n::loadCustomPackNativeEntries(meta.id).size();
        json metaPayload = customPackMetaToJson(meta);
        metaPayload["fileName"] = WinUtils::pathToUtf8(packPath.filename());
        metaPayload["filePath"] = WinUtils::pathToUtf8(packPath);
        metaPayload["fileSizeBytes"] = fileSizeBytes;
        metaPayload["uiCount"] = uiCount;
        metaPayload["nativeCount"] = nativeCount;
        metaPayload["uiEntryCount"] = uiCount;
        metaPayload["nativeEntryCount"] = nativeCount;
        metaPayload["isOfficialOverride"] = isOfficialOverride;
        metaPayload["officialTag"] = officialTag;
        return {
            {"success", true},
            {"found", true},
            {"id", meta.id},
            {"isOfficialOverride", isOfficialOverride},
            {"officialTag", officialTag},
            {"meta", std::move(metaPayload)},
            {"ui", std::move(uiObj)},
        };
    });

    registerAsyncHostHandler("i18n.exportLanguagePack", [](const json& params) -> json {
        const std::string modeRaw = params.is_object() ? params.value("mode", "current") : "current";
        const bool isTemplateMode = (modeRaw == "template");
        std::string baseLangRaw = params.is_object() ? params.value("baseLang", "") : "";
        if (baseLangRaw.empty() || UiI18n::isFollowSystemSetting(baseLangRaw)) {
            const std::string configured = ConfigManager::instance().get<std::string>("/general/language", "auto");
            baseLangRaw = UiI18n::isCustomLanguageSetting(configured)
                ? configured
                : UiI18n::getEffectiveLanguageTag();
        }

        UiLanguage baseOfficialLang = UiLanguage::EnUS;
        std::string sourceCustomPackId;
        if (UiI18n::isCustomLanguageSetting(baseLangRaw)) {
            sourceCustomPackId = UiI18n::extractCustomPackId(baseLangRaw);
            baseOfficialLang = UiI18n::parseLanguageTag(UiI18n::resolveBaseLanguageTagForSetting(baseLangRaw));
        } else {
            baseOfficialLang = UiI18n::parseLanguageTag(baseLangRaw);
            sourceCustomPackId = UiI18n::toCanonicalTag(baseOfficialLang);
        }

        CustomLanguagePackMeta existingMeta{};
        std::string existingUiJsonStr;
        bool existingOfficialOverride = false;
        std::string existingOfficialTag;
        const bool hasExistingSourcePack = !sourceCustomPackId.empty() &&
            UiI18n::loadCustomLanguagePackUiPayload(
                sourceCustomPackId, existingMeta, existingUiJsonStr,
                existingOfficialOverride, existingOfficialTag);

        CustomLanguagePackMeta meta{};
        meta.id = isTemplateMode
            ? std::string("my-lang")
            : (UiI18n::isCustomLanguageSetting(baseLangRaw)
                   ? sourceCustomPackId
                   : std::string(UiI18n::toCanonicalTag(baseOfficialLang)));
        meta.baseLocale = UiI18n::toCanonicalTag(baseOfficialLang);
        meta.dir = UiI18n::isRtlLanguage(baseOfficialLang) ? "rtl" : "ltr";
        meta.name = isTemplateMode
            ? std::string("My Custom Language")
            : std::string(UiI18n::toOfficialEnglishName(baseOfficialLang));
        meta.nativeName = isTemplateMode
            ? std::string("My Custom Language")
            : std::string(UiI18n::toOfficialNativeName(baseOfficialLang));
        meta.appVersion = tools3000::version::string();
        meta.author.clear();

        if (hasExistingSourcePack && !isTemplateMode) {
            meta = existingMeta;
            if (meta.appVersion.empty()) {
                meta.appVersion = tools3000::version::string();
            }
        }

        if (params.is_object() && params.contains("customMeta") && params["customMeta"].is_object()) {
            const auto& cm = params["customMeta"];
            if (cm.contains("baseLocale") && cm["baseLocale"].is_string()) {
                UiLanguage parsedBase = UiLanguage::EnUS;
                if (UiI18n::tryParseOfficialLanguageTag(cm["baseLocale"].get<std::string>(), parsedBase)) {
                    baseOfficialLang = parsedBase;
                    meta.baseLocale = UiI18n::toCanonicalTag(parsedBase);
                    meta.dir = UiI18n::isRtlLanguage(parsedBase) ? "rtl" : "ltr";
                }
            }
            if (cm.contains("id") && cm["id"].is_string() && !cm["id"].get<std::string>().empty()) {
                const std::string reqId = cm["id"].get<std::string>();
                if (!UiI18n::isValidCustomPackId(reqId)) {
                    return {{"success", false}, {"error", "invalid customMeta.id"}};
                }
                UiLanguage matchedOfficial = UiLanguage::EnUS;
                meta.id = UiI18n::tryParseOfficialLanguageTag(reqId, matchedOfficial)
                    ? std::string(UiI18n::toCanonicalTag(matchedOfficial))
                    : reqId;
            }
            if (cm.contains("name") && cm["name"].is_string() && !cm["name"].get<std::string>().empty()) {
                meta.name = cm["name"].get<std::string>();
            }
            if (cm.contains("nativeName") && cm["nativeName"].is_string() && !cm["nativeName"].get<std::string>().empty()) {
                meta.nativeName = cm["nativeName"].get<std::string>();
            }
            if (cm.contains("dir") && cm["dir"].is_string()) {
                const std::string reqDir = WinUtils::toLower(cm["dir"].get<std::string>());
                if (reqDir == "ltr" || reqDir == "rtl") {
                    meta.dir = reqDir;
                }
            }
            if (cm.contains("author") && cm["author"].is_string()) {
                meta.author = cm["author"].get<std::string>();
            }
            if (cm.contains("appVersion") && cm["appVersion"].is_string() && !cm["appVersion"].get<std::string>().empty()) {
                meta.appVersion = cm["appVersion"].get<std::string>();
            }
        }

        if (meta.name.empty()) meta.name = meta.id;
        if (meta.nativeName.empty()) meta.nativeName = meta.name;

        std::map<std::string, std::string> nativeMap = UiI18n::loadNativeEntriesForExport(baseOfficialLang);
        if (!isTemplateMode && hasExistingSourcePack) {
            const auto overlayNative = UiI18n::loadCustomPackNativeEntries(sourceCustomPackId);
            for (const auto& [k, v] : overlayNative) {
                if (!k.empty() && !v.empty()) {
                    nativeMap[k] = v;
                }
            }
        }

        json uiJson = json::object();
        if (params.is_object() && params.contains("uiEntries") && params["uiEntries"].is_object()) {
            uiJson = params["uiEntries"];
        }
        if (!isTemplateMode && hasExistingSourcePack) {
            json parsedUi = json::parse(existingUiJsonStr, nullptr, false);
            if (!parsedUi.is_discarded() && parsedUi.is_object()) {
                if (uiJson.empty()) {
                    uiJson = std::move(parsedUi);
                } else {
                    mergeNonEmptyUiOverrides(uiJson, parsedUi);
                }
            }
        }

        json nativeJson = json::object();
        std::size_t nativeCount = 0;
        for (const auto& [k, v] : nativeMap) {
            nativeJson[k] = v;
            if (!v.empty()) {
                ++nativeCount;
            }
        }
        const std::size_t uiCount = countUiEntriesInJson(uiJson);

        std::optional<std::filesystem::path> destPath;
        const std::string suppliedTarget = params.is_object() ? params.value("targetPath", "") : "";
        if (!suppliedTarget.empty()) {
            const std::filesystem::path candidate = WinUtils::utf8ToPath(suppliedTarget);
            if (!isApprovedDirectLangPackExportPath(candidate)) {
                LOG_WARN("拒绝 WebView IPC 提供的未授权语言包导出路径");
                return {{"success", false}, {"error", "targetPath is outside approved directories"}};
            }
            destPath = candidate;
        } else {
            const std::string dialogTag = (isTemplateMode && meta.id == "my-lang")
                ? meta.baseLocale
                : meta.id;
            destPath = chooseCustomLanguagePackPath(true, dialogTag);
        }
        if (!destPath) {
            return {{"success", false}, {"cancelled", true}};
        }

        json exportDoc = {
            {"schemaVersion", UiI18n::kCustomLanguagePackSchemaVersion},
            {"meta", customPackMetaToJson(meta)},
            {"ui", std::move(uiJson)},
            {"native", std::move(nativeJson)},
        };
        std::string serialized = exportDoc.dump(2, ' ', false, json::error_handler_t::replace);
        serialized.push_back('\n');

        if (!WinUtils::atomicWriteFileWithFlush(destPath->wstring(), serialized)) {
            return {{"success", false}, {"error", "failed to write language pack file"}};
        }

        LOG_INFO("自定义语言包已导出: id={}, uiCount={}, nativeCount={}", meta.id, uiCount, nativeCount);
        return {
            {"success", true},
            {"id", meta.id},
            {"path", WinUtils::pathToUtf8(*destPath)},
            {"uiCount", uiCount},
            {"nativeCount", nativeCount},
        };
    });

    registerAsyncHostHandler("i18n.importLanguagePack", [](const json& params) -> json {
        const std::string rawJsonParam = params.is_object() ? params.value("rawJson", "") : "";
        const std::string filePathParam = params.is_object() ? params.value("filePath", "") : "";
        const bool activate = params.is_object() ? params.value("activate", false) : false;

        std::string payloadText;
        if (!rawJsonParam.empty()) {
            if (rawJsonParam.size() > UiI18n::kMaxCustomLanguagePackBytes) {
                return {
                    {"success", false},
                    {"errors", json::array({"Language pack exceeds maximum size limit (10 MB)"})},
                    {"warnings", json::array()},
                };
            }
            payloadText = rawJsonParam;
        } else {
            std::filesystem::path sourcePath;
            if (!filePathParam.empty()) {
                sourcePath = WinUtils::utf8ToPath(filePathParam);
                uint64_t sz = 0;
                if (!isSafeCustomLangPackInputFile(sourcePath, sz)) {
                    LOG_WARN("拒绝 WebView IPC 提供的未授权语言包导入路径");
                    const std::string reason = (sz > UiI18n::kMaxCustomLanguagePackBytes)
                        ? "Language pack exceeds maximum size limit (10 MB)"
                        : "Invalid, unreadable, or oversized language pack file path";
                    return {
                        {"success", false},
                        {"errors", json::array({reason})},
                        {"warnings", json::array()},
                    };
                }
            } else {
                const auto selected = chooseCustomLanguagePackPath(false, "");
                if (!selected) {
                    return {{"success", false}, {"cancelled", true}};
                }
                sourcePath = *selected;
                uint64_t sz = 0;
                if (!isSafeCustomLangPackInputFile(sourcePath, sz)) {
                    const std::string reason = (sz > UiI18n::kMaxCustomLanguagePackBytes)
                        ? "Language pack exceeds maximum size limit (10 MB)"
                        : "Selected file is unreadable or exceeds 10 MB limit";
                    return {
                        {"success", false},
                        {"errors", json::array({reason})},
                        {"warnings", json::array()},
                    };
                }
            }

            std::ifstream ifs(sourcePath, std::ios::binary);
            if (!ifs.is_open()) {
                return {
                    {"success", false},
                    {"errors", json::array({"Failed to open language pack file"})},
                    {"warnings", json::array()},
                };
            }
            payloadText.assign((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
            if (payloadText.size() > UiI18n::kMaxCustomLanguagePackBytes) {
                return {
                    {"success", false},
                    {"errors", json::array({"Language pack exceeds maximum size limit (10 MB)"})},
                    {"warnings", json::array()},
                };
            }
        }

        const auto validation = UiI18n::validateCustomLanguagePackJson(payloadText);
        if (!validation.valid) {
            return {
                {"success", false},
                {"errors", validation.errors},
                {"warnings", validation.warnings},
            };
        }

        if (!UiI18n::isValidCustomPackId(validation.meta.id)) {
            return {
                {"success", false},
                {"errors", json::array({"Invalid meta.id"})},
                {"warnings", validation.warnings},
            };
        }

        const auto customDir = UiI18n::getCustomLanguagePackDirectory();
        std::error_code dirEc;
        std::filesystem::create_directories(customDir, dirEc);
        const auto destPath = UiI18n::resolveCustomPackFilePath(validation.meta.id);
        if (destPath.empty()) {
            return {
                {"success", false},
                {"errors", json::array({"Failed to resolve destination language pack path"})},
                {"warnings", validation.warnings},
            };
        }

        // 规范化 meta 字段后原子写入 locales/custom/<id>.t3klang.json
        std::string_view stripped(payloadText);
        if (stripped.size() >= 3 &&
            static_cast<unsigned char>(stripped[0]) == 0xEFu &&
            static_cast<unsigned char>(stripped[1]) == 0xBBu &&
            static_cast<unsigned char>(stripped[2]) == 0xBFu) {
            stripped.remove_prefix(3);
        }
        json doc = json::parse(stripped.begin(), stripped.end(), nullptr, false);
        if (doc.is_discarded() || !doc.is_object()) {
            return {
                {"success", false},
                {"errors", json::array({"Failed to parse validated language pack JSON"})},
                {"warnings", validation.warnings},
            };
        }
        doc["schemaVersion"] = UiI18n::kCustomLanguagePackSchemaVersion;
        doc["meta"] = customPackMetaToJson(validation.meta);
        if (!doc.contains("ui") || !doc["ui"].is_object()) {
            doc["ui"] = json::object();
        }
        if (!doc.contains("native") || !doc["native"].is_object()) {
            doc["native"] = json::object();
        }
        std::string normalizedText = doc.dump(2, ' ', false, json::error_handler_t::replace);
        normalizedText.push_back('\n');

        if (!WinUtils::atomicWriteFileWithFlush(destPath.wstring(), normalizedText)) {
            return {
                {"success", false},
                {"errors", json::array({"Failed to save imported language pack"})},
                {"warnings", validation.warnings},
            };
        }

        UiI18n::reloadCustomPacks();

        const std::string targetLangSetting = validation.isOfficialOverride
            ? validation.officialTag
            : ("custom:" + validation.meta.id);
        if (activate) {
            auto& cfg = ConfigManager::instance();
            (void)cfg.mergePatch({
                {"general", {
                    {"language", targetLangSetting},
                    {"languageExplicit", true}
                }}
            }, "/general");
            UiI18n::setConfiguredLanguage(targetLangSetting);
            UiI18n::reloadCustomPacks();
            Logger::setLanguage(targetLangSetting);
        }

        broadcastAppearanceChangedEvent(true);
        LOG_INFO("自定义语言包已导入: id={}, officialOverride={}, activated={}",
                 validation.meta.id, validation.isOfficialOverride, activate);

        CustomLanguagePackSummary importedSummary{};
        importedSummary.meta = validation.meta;
        importedSummary.filePath = WinUtils::pathToUtf8(destPath);
        importedSummary.uiEntryCount = validation.uiEntryCount;
        importedSummary.nativeEntryCount = validation.nativeEntryCount;
        importedSummary.isOfficialOverride = validation.isOfficialOverride;
        importedSummary.officialTag = validation.officialTag;
        importedSummary.fileSizeBytes = normalizedText.size();

        return {
            {"success", true},
            {"id", validation.meta.id},
            {"isOfficialOverride", validation.isOfficialOverride},
            {"officialTag", validation.officialTag},
            {"languageSetting", targetLangSetting},
            {"activated", activate},
            {"path", importedSummary.filePath},
            {"uiCount", validation.uiEntryCount},
            {"nativeCount", validation.nativeEntryCount},
            {"uiEntryCount", validation.uiEntryCount},
            {"nativeEntryCount", validation.nativeEntryCount},
            {"meta", customPackMetaToJson(validation.meta)},
            {"pack", customPackSummaryToJson(importedSummary, UiI18n::getActiveCustomPackId())},
            {"warnings", validation.warnings},
        };
    });

    registerAsyncHostHandler("i18n.removeCustomPack", [](const json& params) -> json {
        const std::string rawId = params.is_object() ? params.value("id", "") : "";
        if (!UiI18n::isValidCustomPackId(rawId)) {
            return {{"success", false}, {"error", "invalid custom pack id"}};
        }

        // 删除前先查询其基线语种，以便当前正在使用 "custom:<id>" 时平滑回切
        std::string packBaseLocale;
        {
            CustomLanguagePackMeta meta{};
            std::string uiJson;
            bool isOfficial = false;
            std::string officialTag;
            if (UiI18n::loadCustomLanguagePackUiPayload(rawId, meta, uiJson, isOfficial, officialTag)) {
                packBaseLocale = meta.baseLocale;
            }
        }

        const auto packPath = UiI18n::resolveCustomPackFilePath(rawId);
        if (packPath.empty()) {
            return {{"success", false}, {"error", "invalid custom pack id"}};
        }

        bool removed = false;
        const DWORD attrs = GetFileAttributesW(packPath.c_str());
        if (attrs != INVALID_FILE_ATTRIBUTES) {
            if ((attrs & FILE_ATTRIBUTE_DIRECTORY) != 0 ||
                (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
                return {{"success", false}, {"error", "refused to remove unsafe custom pack path"}};
            }
            std::error_code ec;
            removed = std::filesystem::remove(packPath, ec) && !ec;
        }

        auto& cfg = ConfigManager::instance();
        const std::string currentLang = cfg.get<std::string>("/general/language", "auto");
        const std::string activeExtId = UiI18n::extractCustomPackId(currentLang);
        std::string fallbackLanguage;
        if (!activeExtId.empty() &&
            WinUtils::toLower(activeExtId) == WinUtils::toLower(rawId)) {
            UiLanguage parsedBase = UiLanguage::EnUS;
            if (!packBaseLocale.empty() && UiI18n::tryParseOfficialLanguageTag(packBaseLocale, parsedBase)) {
                fallbackLanguage = UiI18n::toCanonicalTag(parsedBase);
            } else {
                fallbackLanguage = "auto";
            }
            const bool isExplicit = !UiI18n::isFollowSystemSetting(fallbackLanguage);
            (void)cfg.mergePatch({
                {"general", {
                    {"language", fallbackLanguage},
                    {"languageExplicit", isExplicit}
                }}
            }, "/general");
            UiI18n::setConfiguredLanguage(fallbackLanguage);
            Logger::setLanguage(fallbackLanguage);
        }

        UiI18n::reloadCustomPacks();
        broadcastAppearanceChangedEvent(true);
        LOG_INFO("自定义语言包已移除: id={}, fallbackLanguage={}", rawId, fallbackLanguage);

        return {
            {"success", true},
            {"removed", removed},
            {"id", rawId},
            {"fallbackLanguage", fallbackLanguage},
        };
    });

    registerAsyncHostHandler("i18n.reloadCustomPacks", [](const json&) -> json {
        UiI18n::reloadCustomPacks();
        broadcastAppearanceChangedEvent(true);
        const auto dir = UiI18n::getCustomLanguagePackDirectory();
        const std::string activeId = UiI18n::getActiveCustomPackId();
        const auto packs = UiI18n::listCustomLanguagePacks();
        json arr = json::array();
        for (const auto& pack : packs) {
            arr.push_back(customPackSummaryToJson(pack, activeId));
        }
        LOG_INFO("自定义语言包热重载完成: count={}", packs.size());
        return {
            {"success", true},
            {"directory", WinUtils::pathToUtf8(dir)},
            {"activeCustomPackId", activeId},
            {"packs", std::move(arr)},
        };
    });

    registerAsyncHostHandler("i18n.openCustomPacksFolder", [](const json& params) -> json {
        const auto dir = UiI18n::getCustomLanguagePackDirectory();
        std::error_code ec;
        std::filesystem::create_directories(dir, ec);
        const std::string resolvedUtf8 = WinUtils::pathToUtf8(dir);
        if (ec && !std::filesystem::exists(dir, ec)) {
            return {{"success", false}, {"path", resolvedUtf8}, {"error", "failed to create custom language packs directory"}};
        }
        if (params.is_object() && params.value("dryRun", false)) {
            return {{"success", true}, {"path", resolvedUtf8}};
        }
        const HINSTANCE hInst = ShellExecuteW(
            nullptr, L"explore", dir.wstring().c_str(), nullptr, nullptr, SW_SHOWNORMAL);
        const bool ok = reinterpret_cast<INT_PTR>(hInst) > 32;
        return {
            {"success", ok},
            {"path", resolvedUtf8},
            {"error", ok ? "" : "failed to open custom language packs folder"},
        };
    });
    registerAsyncHostHandler("capture.browseDirectory", [](const json&) -> json {
        const auto selected = choosePath(false, true);
        return selected ? json(WinUtils::wstringToUtf8(selected->wstring())) : json(nullptr);
    });
    registerAsyncHostHandler("search.browseExcludeDirectory", [](const json&) -> json {
        const auto selected = choosePath(false, true);
        return selected ? json(WinUtils::wstringToUtf8(selected->wstring())) : json(nullptr);
    });
    registerAsyncHostHandler("capture.openSaveDirectory", [](const json& params) -> json {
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
    registerSystemInteractionHandlers(*this);
    registerHostHandler("app.checkForUpdates", [](const json&) -> json {
        const bool started = UpdateChecker::instance().checkAsync(true);
        return {{"success", true}, {"started", started}};
    });
    registerHostHandler("app.getUpdateState", [](const json&) -> json {
        auto state = json::parse(UpdateChecker::instance().getStateJsonString(), nullptr, false);
        if (!state.is_object()) state = json::object();
        state["success"] = true;
        return state;
    });
    registerHostHandler("tray.getSnapshot", [this](const json&) -> json {
        auto safeCall = [this](const std::string& method, const json& params = json::object()) -> json {
            if (!hasHandler(method)) return json::object();
            try {
                return invokeHandler(method, params);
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
        };
    });
    registerHostHandler("app.downloadUpdate", [](const json&) -> json {
        const bool started = UpdateChecker::instance().downloadUpdateAsync();
        auto state = json::parse(UpdateChecker::instance().getStateJsonString(), nullptr, false);
        if (!state.is_object()) state = json::object();
        state["success"] = true;
        state["started"] = started;
        return state;
    });
    registerHostHandler("app.installUpdate", [](const json&) -> json {
        std::string err;
        const bool ok = UpdateChecker::instance().installDownloadedUpdate(err);
        return {{"success", ok}, {"cancelled", err == "cancelled"}, {"error", err}};
    });
    registerHostHandler("app.dismissUpdate", [](const json&) -> json {
        const bool dismissed = UpdateChecker::instance().dismissCurrentUpdate();
        auto state = json::parse(UpdateChecker::instance().getStateJsonString(), nullptr, false);
        if (!state.is_object()) state = json::object();
        state["success"] = true;
        state["dismissedAction"] = dismissed;
        return state;
    });
    registerHostHandler("app.getChangelogState", [](const json&) -> json {
        auto state = json::parse(UpdateChecker::instance().getChangelogStateJsonString(), nullptr, false);
        if (!state.is_object()) state = json::object();
        state["success"] = true;
        return state;
    });
    registerHostHandler("app.markChangelogSeen", [](const json&) -> json {
        const bool saved = UpdateChecker::instance().markChangelogSeen();
        auto state = json::parse(UpdateChecker::instance().getChangelogStateJsonString(), nullptr, false);
        if (!state.is_object()) state = json::object();
        state["success"] = saved;
        return state;
    });

    // ── 配置云备份与恢复 (同步盘 OneDrive/Google Drive · WebDAV · S3 SigV4) ───
    registerAsyncHostHandler("backup.browseDirectory", [](const json&) -> json {
        const auto selected = choosePath(false, true);
        return selected ? json(WinUtils::wstringToUtf8(selected->wstring())) : json(nullptr);
    });

    registerAsyncHostHandler("backup.getSettings", [](const json&) -> json {
        using tools3000::core::backup::ConfigBackupService;
        const auto s = ConfigBackupService::instance().getSettings();
        const auto folders = ConfigBackupService::detectLocalSyncFolders();
        return {
            {"success", true},
            {"settings", ConfigBackupService::settingsToJson(s)},
            {"detectedFolders", ConfigBackupService::detectedFoldersToJson(folders)},
        };
    });

    registerAsyncHostHandler("backup.saveSettings", [](const json& params) -> json {
        using namespace tools3000::core::backup;
        if (!params.is_object()) {
            return {{"success", false}, {"errorCode", "invalid_params"}};
        }
        auto current = ConfigBackupService::instance().getSettings();
        CloudBackupSecretUpdates secrets{};

        if (params.contains("enabled") && params["enabled"].is_boolean()) current.enabled = params["enabled"].get<bool>();
        if (params.contains("provider") && params["provider"].is_string()) {
            const auto p = ConfigBackupService::providerFromString(params["provider"].get<std::string>());
            if (p != BackupProviderType::None) current.provider = p;
        }
        if (params.contains("autoBackupOnExit") && params["autoBackupOnExit"].is_boolean()) {
            current.autoBackupOnExit = params["autoBackupOnExit"].get<bool>();
        }
        if (params.contains("keepCount") && params["keepCount"].is_number_integer()) {
            current.keepCount = params["keepCount"].get<int>();
        }
        if (params.contains("encryptionEnabled") && params["encryptionEnabled"].is_boolean()) {
            current.encryptionEnabled = params["encryptionEnabled"].get<bool>();
        }
        if (params.contains("folderPath") && params["folderPath"].is_string()) {
            current.folderPath = params["folderPath"].get<std::string>();
        }
        if (params.contains("webdavUrl") && params["webdavUrl"].is_string()) {
            current.webdavUrl = params["webdavUrl"].get<std::string>();
        }
        if (params.contains("webdavUsername") && params["webdavUsername"].is_string()) {
            current.webdavUsername = params["webdavUsername"].get<std::string>();
        }
        if (params.value("clearWebdavPassword", false)) {
            secrets.updateWebdavPassword = true;
            secrets.webdavPassword.clear();
        } else if (params.contains("webdavPassword") && params["webdavPassword"].is_string() &&
                   !params["webdavPassword"].get<std::string>().empty()) {
            secrets.updateWebdavPassword = true;
            secrets.webdavPassword = params["webdavPassword"].get<std::string>();
        }
        if (params.contains("s3Endpoint") && params["s3Endpoint"].is_string()) {
            current.s3Endpoint = params["s3Endpoint"].get<std::string>();
        }
        if (params.contains("s3Region") && params["s3Region"].is_string()) {
            current.s3Region = params["s3Region"].get<std::string>();
        }
        if (params.contains("s3Bucket") && params["s3Bucket"].is_string()) {
            current.s3Bucket = params["s3Bucket"].get<std::string>();
        }
        if (params.contains("s3Prefix") && params["s3Prefix"].is_string()) {
            current.s3Prefix = params["s3Prefix"].get<std::string>();
        }
        if (params.contains("s3AccessKeyId") && params["s3AccessKeyId"].is_string()) {
            current.s3AccessKeyId = params["s3AccessKeyId"].get<std::string>();
        }
        if (params.contains("s3ForcePathStyle") && params["s3ForcePathStyle"].is_boolean()) {
            current.s3ForcePathStyle = params["s3ForcePathStyle"].get<bool>();
        }
        if (params.value("clearS3SecretKey", false)) {
            secrets.updateS3SecretKey = true;
            secrets.s3SecretKey.clear();
        } else if (params.contains("s3SecretKey") && params["s3SecretKey"].is_string() &&
                   !params["s3SecretKey"].get<std::string>().empty()) {
            secrets.updateS3SecretKey = true;
            secrets.s3SecretKey = params["s3SecretKey"].get<std::string>();
        }
        if (params.value("clearEncryptionPassphrase", false)) {
            secrets.updateEncryptionPassphrase = true;
            secrets.encryptionPassphrase.clear();
        } else if (params.contains("encryptionPassphrase") && params["encryptionPassphrase"].is_string() &&
                   !params["encryptionPassphrase"].get<std::string>().empty()) {
            secrets.updateEncryptionPassphrase = true;
            secrets.encryptionPassphrase = params["encryptionPassphrase"].get<std::string>();
        }

        const bool ok = ConfigBackupService::instance().saveSettings(current, secrets);
        const auto updated = ConfigBackupService::instance().getSettings();
        return {
            {"success", ok},
            {"settings", ConfigBackupService::settingsToJson(updated)},
        };
    });

    registerAsyncHostHandler("backup.testConnection", [](const json& params) -> json {
        using tools3000::core::backup::ConfigBackupService;
        const json* draft = params.is_object() && !params.empty() ? &params : nullptr;
        const auto res = ConfigBackupService::instance().testConnection(draft);
        return ConfigBackupService::resultToJson(res);
    });

    registerAsyncHostHandler("backup.backupNow", [](const json&) -> json {
        using tools3000::core::backup::ConfigBackupService;
        const auto res = ConfigBackupService::instance().backupNow();
        json out = ConfigBackupService::resultToJson(res);
        out["settings"] = ConfigBackupService::settingsToJson(ConfigBackupService::instance().getSettings());
        return out;
    });

    registerAsyncHostHandler("backup.listSnapshots", [](const json& params) -> json {
        using tools3000::core::backup::ConfigBackupService;
        const json* draft = params.is_object() && !params.empty() ? &params : nullptr;
        const auto res = ConfigBackupService::instance().listSnapshots(draft);
        return ConfigBackupService::resultToJson(res);
    });

    registerAsyncHostHandler("backup.restoreSnapshot", [](const json& params) -> json {
        using tools3000::core::backup::ConfigBackupService;
        const std::string snapshotId = params.is_object() ? params.value("snapshotId", "") : "";
        const std::string passphrase = params.is_object() ? params.value("passphrase", "") : "";
        if (snapshotId.empty()) {
            return {{"success", false}, {"errorCode", "invalid_snapshot_id"}};
        }
        const auto res = ConfigBackupService::instance().restoreSnapshot(snapshotId, passphrase);
        return ConfigBackupService::resultToJson(res);
    });
    // ── 应用系统信息 ─────────────────────────────────────────────────────
    registerHostHandler("app.getSystemInfo", [](const json&) -> json {
        SYSTEM_INFO si{};
        GetNativeSystemInfo(&si);

        MEMORYSTATUSEX memInfo{};
        memInfo.dwLength = sizeof(memInfo);
        GlobalMemoryStatusEx(&memInfo);

        std::string arch = "x64";
        USHORT processMachine = IMAGE_FILE_MACHINE_UNKNOWN;
        USHORT nativeMachine = IMAGE_FILE_MACHINE_UNKNOWN;
        if (IsWow64Process2(GetCurrentProcess(), &processMachine, &nativeMachine) &&
            nativeMachine != IMAGE_FILE_MACHINE_UNKNOWN) {
            if (nativeMachine == IMAGE_FILE_MACHINE_ARM64) {
                arch = "ARM64";
            } else if (nativeMachine == IMAGE_FILE_MACHINE_AMD64) {
                arch = "x64";
            } else if (nativeMachine == IMAGE_FILE_MACHINE_I386) {
                arch = "x86";
            }
        } else if (si.wProcessorArchitecture == PROCESSOR_ARCHITECTURE_ARM64) {
            arch = "ARM64";
        } else if (si.wProcessorArchitecture == PROCESSOR_ARCHITECTURE_INTEL) {
            arch = "x86";
        }

        return {
            {"version", UpdateChecker::currentVersion()},
            {"buildDate", tools3000::version::buildDate()},
            {"cpuArch", arch},
            {"cpuCores", si.dwNumberOfProcessors},
            {"totalMemoryGB", memInfo.ullTotalPhys / (1024.0 * 1024.0 * 1024.0)},
            {"dpiScale", WinUtils::getDpiScale()},
            {"language", UiI18n::getSystemLanguageTag()},
            {"systemLanguage", UiI18n::getSystemLanguageTag()},
            {"rawSystemLanguage", UiI18n::getRawSystemLocaleTag()}
        };
    });

    // ── 全站窗口/进程原始软件图标统一管线（进程内有界 LRU 缓存 + WM_GETICON / GCLP_HICONSM -> exe 图标回退）──
    struct BoundedIconLruCache {
        enum : size_t { kCapacity = 256u };
        std::mutex mutex;
        std::list<std::pair<std::wstring, std::string>> lru;
        std::unordered_map<std::wstring, std::list<std::pair<std::wstring, std::string>>::iterator> index;

        bool get(const std::wstring& key, std::string& outVal) {
            if (key.empty()) return false;
            std::lock_guard lock(mutex);
            auto it = index.find(key);
            if (it == index.end()) return false;
            lru.splice(lru.begin(), lru, it->second);
            outVal = it->second->second;
            return true;
        }

        void put(const std::wstring& key, const std::string& val) {
            if (key.empty() || val.empty()) return;
            std::lock_guard lock(mutex);
            auto it = index.find(key);
            if (it != index.end()) {
                it->second->second = val;
                lru.splice(lru.begin(), lru, it->second);
                return;
            }
            if (lru.size() >= kCapacity) {
                index.erase(lru.back().first);
                lru.pop_back();
            }
            lru.emplace_front(key, val);
            index.emplace(key, lru.begin());
        }
    };

    static BoundedIconLruCache s_windowExeIconCache;
    static BoundedIconLruCache s_processIconCache;
    static BoundedIconLruCache s_processPathCache;

    auto normalizeIconCacheKey = [](std::wstring raw) -> std::wstring {
        raw = WinUtils::toLower(std::move(raw));
        std::replace(raw.begin(), raw.end(), L'/', L'\\');
        return raw;
    };

    auto encodeHiconToPngDataUrl = [](HICON hIcon) -> std::string {
        if (!hIcon) return {};
        ICONINFO iconInfo{};
        if (!GetIconInfo(hIcon, &iconInfo)) return {};

        struct IconBitmapGuard {
            HBITMAP hColor = nullptr;
            HBITMAP hMask = nullptr;
            ~IconBitmapGuard() noexcept {
                if (hColor) DeleteObject(hColor);
                if (hMask) DeleteObject(hMask);
            }
        } bmpGuard{iconInfo.hbmColor, iconInfo.hbmMask};

        BITMAP bm{};
        HBITMAP sizeSrc = iconInfo.hbmColor ? iconInfo.hbmColor : iconInfo.hbmMask;
        if (!sizeSrc || GetObjectW(sizeSrc, sizeof(bm), &bm) == 0) {
            return {};
        }
        int width = bm.bmWidth;
        int height = iconInfo.hbmColor ? bm.bmHeight : (bm.bmHeight / 2);
        if (width <= 0 || height <= 0 || width > 256 || height > 256) {
            width = 32;
            height = 32;
        }

        HDC hdcScreen = GetDC(nullptr);
        if (!hdcScreen) return {};
        HDC hdcMem = CreateCompatibleDC(hdcScreen);
        if (!hdcMem) {
            ReleaseDC(nullptr, hdcScreen);
            return {};
        }

        BITMAPINFO bi{};
        bi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bi.bmiHeader.biWidth = width;
        bi.bmiHeader.biHeight = -height; // Top-down BGRA
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;

        void* pBits = nullptr;
        HBITMAP hDib = CreateDIBSection(hdcMem, &bi, DIB_RGB_COLORS, &pBits, nullptr, 0);
        std::string dataUrl;
        if (hDib && pBits) {
            HGDIOBJ hOldBmp = SelectObject(hdcMem, hDib);
            const size_t totalPixels = static_cast<size_t>(width) * static_cast<size_t>(height);
            std::memset(pBits, 0, totalPixels * 4u);
            DrawIconEx(hdcMem, 0, 0, hIcon, width, height, 0, nullptr, DI_NORMAL);

            auto* pixels = static_cast<uint32_t*>(pBits);
            bool hasAlpha = false;
            for (size_t i = 0; i < totalPixels; ++i) {
                if ((pixels[i] & 0xFF000000u) != 0u) {
                    hasAlpha = true;
                    break;
                }
            }
            if (!hasAlpha && iconInfo.hbmMask) {
                BITMAP maskBm{};
                const int maskH =
                    (GetObjectW(iconInfo.hbmMask, sizeof(maskBm), &maskBm) && maskBm.bmHeight >= height)
                        ? maskBm.bmHeight
                        : height;
                BITMAPINFO maskBi{};
                maskBi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
                maskBi.bmiHeader.biWidth = width;
                maskBi.bmiHeader.biHeight = -maskH;
                maskBi.bmiHeader.biPlanes = 1;
                maskBi.bmiHeader.biBitCount = 32;
                maskBi.bmiHeader.biCompression = BI_RGB;
                std::vector<uint32_t> maskPixels(static_cast<size_t>(width) * static_cast<size_t>(maskH), 0u);
                if (GetDIBits(hdcScreen, iconInfo.hbmMask, 0, static_cast<UINT>(maskH),
                              maskPixels.data(), &maskBi, DIB_RGB_COLORS) > 0) {
                    for (size_t i = 0; i < totalPixels; ++i) {
                        if ((maskPixels[i] & 0x00FFFFFFu) == 0x00FFFFFFu) {
                            pixels[i] = 0x00000000u;
                        } else {
                            pixels[i] |= 0xFF000000u;
                        }
                    }
                }
            }

            // 通过 WIC 将 32 位 BGRA 缓冲编码为透明 PNG（线程安全，零 Gdiplus 全局状态竞争）
            const HRESULT comHr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
            const bool needUninit = SUCCEEDED(comHr);
            struct ComGuard {
                bool active = false;
                ~ComGuard() noexcept {
                    if (active) CoUninitialize();
                }
            } comGuard{needUninit};

            if (SUCCEEDED(comHr) || comHr == RPC_E_CHANGED_MODE) {
                Microsoft::WRL::ComPtr<IWICImagingFactory> factory;
                if (SUCCEEDED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                                               IID_PPV_ARGS(&factory))) && factory) {
                    Microsoft::WRL::ComPtr<IWICBitmap> wicBmp;
                    if (SUCCEEDED(factory->CreateBitmapFromMemory(
                            static_cast<UINT>(width),
                            static_cast<UINT>(height),
                            GUID_WICPixelFormat32bppBGRA,
                            static_cast<UINT>(width * 4),
                            static_cast<UINT>(totalPixels * 4u),
                            static_cast<BYTE*>(pBits),
                            &wicBmp)) && wicBmp) {
                        Microsoft::WRL::ComPtr<IStream> stream;
                        if (SUCCEEDED(CreateStreamOnHGlobal(nullptr, TRUE, &stream)) && stream) {
                            Microsoft::WRL::ComPtr<IWICBitmapEncoder> encoder;
                            Microsoft::WRL::ComPtr<IWICBitmapFrameEncode> frame;
                            if (SUCCEEDED(factory->CreateEncoder(GUID_ContainerFormatPng, nullptr, &encoder)) &&
                                encoder &&
                                SUCCEEDED(encoder->Initialize(stream.Get(), WICBitmapEncoderNoCache)) &&
                                SUCCEEDED(encoder->CreateNewFrame(&frame, nullptr)) && frame &&
                                SUCCEEDED(frame->Initialize(nullptr)) &&
                                SUCCEEDED(frame->SetSize(static_cast<UINT>(width), static_cast<UINT>(height))) &&
                                SUCCEEDED(frame->WriteSource(wicBmp.Get(), nullptr)) &&
                                SUCCEEDED(frame->Commit()) &&
                                SUCCEEDED(encoder->Commit())) {
                                STATSTG st{};
                                HGLOBAL hMem = nullptr;
                                if (SUCCEEDED(stream->Stat(&st, STATFLAG_NONAME)) &&
                                    st.cbSize.QuadPart > 0 &&
                                    SUCCEEDED(GetHGlobalFromStream(stream.Get(), &hMem)) && hMem) {
                                    const size_t pngBytes = static_cast<size_t>(
                                        (std::min)(static_cast<ULONGLONG>(GlobalSize(hMem)), st.cbSize.QuadPart));
                                    if (const void* locked = GlobalLock(hMem)) {
                                        std::vector<uint8_t> raw(
                                            static_cast<const uint8_t*>(locked),
                                            static_cast<const uint8_t*>(locked) + pngBytes);
                                        GlobalUnlock(hMem);
                                        const std::string b64 = WinUtils::base64Encode(raw);
                                        if (!b64.empty()) {
                                            dataUrl = "data:image/png;base64," + b64;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            SelectObject(hdcMem, hOldBmp);
            DeleteObject(hDib);
        }
        DeleteDC(hdcMem);
        ReleaseDC(nullptr, hdcScreen);
        return dataUrl;
    };

    auto queryWindowIconHandle = [](HWND hwnd) -> HICON {
        if (!hwnd || !IsWindow(hwnd)) return nullptr;
        DWORD_PTR iconRes = 0;
        for (WPARAM iconType : {static_cast<WPARAM>(ICON_SMALL2),
                                static_cast<WPARAM>(ICON_SMALL),
                                static_cast<WPARAM>(ICON_BIG)}) {
            iconRes = 0;
            if (SendMessageTimeoutW(hwnd, WM_GETICON, iconType, 0,
                                    SMTO_ABORTIFHUNG | SMTO_BLOCK, 60, &iconRes) != 0 &&
                iconRes != 0) {
                return reinterpret_cast<HICON>(iconRes);
            }
        }
        if (ULONG_PTR clsSmall = GetClassLongPtrW(hwnd, GCLP_HICONSM); clsSmall != 0) {
            return reinterpret_cast<HICON>(clsSmall);
        }
        if (ULONG_PTR clsBig = GetClassLongPtrW(hwnd, GCLP_HICON); clsBig != 0) {
            return reinterpret_cast<HICON>(clsBig);
        }
        return nullptr;
    };

    auto isMultiAppContainerExe = [](const std::wstring& normalizedPath) -> bool {
        const size_t slash = normalizedPath.find_last_of(L'\\');
        const std::wstring_view fname = (slash != std::wstring::npos)
            ? std::wstring_view(normalizedPath).substr(slash + 1u)
            : std::wstring_view(normalizedPath);
        return fname == L"applicationframehost.exe" || fname == L"explorer.exe" ||
               fname == L"javaw.exe" || fname == L"java.exe" || fname == L"pythonw.exe";
    };

    auto extractWindowIconDataUrl = [normalizeIconCacheKey, encodeHiconToPngDataUrl,
                                     queryWindowIconHandle, isMultiAppContainerExe](
                                        HWND hwnd, const std::wstring& exePathW) -> std::string {
        const std::wstring exeKey = normalizeIconCacheKey(exePathW);
        const bool canCacheByExe = !exeKey.empty() && !isMultiAppContainerExe(exeKey);

        if (canCacheByExe) {
            std::string cached;
            if (s_windowExeIconCache.get(exeKey, cached)) {
                return cached;
            }
        }

        // 1. 优先从窗口句柄提取原图标 (WM_GETICON / GCLP_HICONSM / GCLP_HICON)
        std::string dataUrl;
        if (HICON hIcon = queryWindowIconHandle(hwnd)) {
            dataUrl = encodeHiconToPngDataUrl(hIcon);
        }

        // 2. 回退可执行文件原生图标提取管线 (WinUtils::getFileTypeIconBase64)
        if (dataUrl.empty() && !exePathW.empty()) {
            dataUrl = WinUtils::getFileTypeIconBase64(L".exe", false, exePathW);
        }

        if (canCacheByExe && !dataUrl.empty()) {
            s_windowExeIconCache.put(exeKey, dataUrl);
        }
        return dataUrl;
    };

    auto resolveExePathFromAppPaths = [](const std::wstring& rawProcName) -> std::wstring {
        if (rawProcName.empty()) return {};
        std::wstring fileName = rawProcName;
        if (const size_t slash = fileName.find_last_of(L"\\/"); slash != std::wstring::npos) {
            fileName = fileName.substr(slash + 1u);
        }
        if (fileName.empty()) return {};
        std::wstring withExe = fileName;
        if (WinUtils::toLower(withExe).rfind(L".exe") != withExe.size() - 4u || withExe.size() < 4u) {
            withExe += L".exe";
        }

        auto cleanAndVerifyPath = [](std::wstring raw) -> std::wstring {
            while (!raw.empty() && (raw.front() == L' ' || raw.front() == L'\t' || raw.front() == L'"')) {
                raw.erase(raw.begin());
            }
            while (!raw.empty() && (raw.back() == L' ' || raw.back() == L'\t' || raw.back() == L'"' || raw.back() == L'\0')) {
                raw.pop_back();
            }
            if (raw.empty()) return {};
            if (raw.find(L'%') != std::wstring::npos) {
                wchar_t expanded[32768]{};
                const DWORD n = ExpandEnvironmentStringsW(raw.c_str(), expanded, static_cast<DWORD>(std::size(expanded)));
                if (n > 0 && n < std::size(expanded)) {
                    raw.assign(expanded);
                }
            }
            const DWORD attrs = GetFileAttributesW(raw.c_str());
            if (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0) {
                return raw;
            }
            return {};
        };

        auto queryRegAppPath = [&](HKEY rootKey, const std::wstring& subName) -> std::wstring {
            const std::wstring subKey = L"Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\" + subName;
            HKEY hKey = nullptr;
            if (RegOpenKeyExW(rootKey, subKey.c_str(), 0, KEY_READ, &hKey) != ERROR_SUCCESS) {
                return {};
            }
            wchar_t valBuf[4096]{};
            DWORD valBytes = sizeof(valBuf);
            DWORD type = 0;
            std::wstring found;
            if (RegQueryValueExW(hKey, nullptr, nullptr, &type, reinterpret_cast<LPBYTE>(valBuf), &valBytes) == ERROR_SUCCESS &&
                (type == REG_SZ || type == REG_EXPAND_SZ) && valBytes >= sizeof(wchar_t)) {
                found = cleanAndVerifyPath(std::wstring(valBuf, valBytes / sizeof(wchar_t)));
            }
            RegCloseKey(hKey);
            return found;
        };

        for (const std::wstring& candidate : {fileName, withExe}) {
            if (auto p = queryRegAppPath(HKEY_CURRENT_USER, candidate); !p.empty()) return p;
            if (auto p = queryRegAppPath(HKEY_LOCAL_MACHINE, candidate); !p.empty()) return p;
        }

        // 系统 PATH 兜底（覆盖 notepad.exe / explorer.exe / cmd.exe / powershell.exe 等内置程序）
        wchar_t foundBuf[4096]{};
        const DWORD len = SearchPathW(nullptr, withExe.c_str(), nullptr,
                                      static_cast<DWORD>(std::size(foundBuf)), foundBuf, nullptr);
        if (len > 0 && len < std::size(foundBuf)) {
            return cleanAndVerifyPath(std::wstring(foundBuf, len));
        }
        return {};
    };

    // ── 打开的窗口与进程枚举（严格过滤 Tools3000 自身套件进程并自动穿透 UWP 壳，附带 exePath 与原生图标）──
    registerHostHandler("window.getOpenWindows", [extractWindowIconDataUrl](const json&) -> json {
        struct WindowItem {
            HWND hwnd = nullptr;
            std::string title;
            std::string processName;
            std::string windowClass;
            DWORD pid = 0;
            std::wstring exePathW;
        };

        std::vector<WindowItem> windows;
        EnumWindows([](HWND hwnd, LPARAM lParam) -> BOOL {
            if (!IsWindowVisible(hwnd) || ScreenWindowPicker::isWindowCloaked(hwnd)) return TRUE;

            RECT rc{};
            if (GetWindowRect(hwnd, &rc)) {
                if ((rc.right - rc.left) <= 50 || (rc.bottom - rc.top) <= 50) return TRUE;
            }

            LONG exStyle = GetWindowLongW(hwnd, GWL_EXSTYLE);
            if ((exStyle & WS_EX_TOOLWINDOW) && !(exStyle & WS_EX_APPWINDOW)) return TRUE;

            wchar_t cls[256]{};
            GetClassNameW(hwnd, cls, 256);
            std::wstring clsStr = cls;
            std::wstring title = WinUtils::getWindowTitle(hwnd);
            if (title.empty()) return TRUE;
            if (ScreenWindowPicker::isIgnoredShellWindow(clsStr, title)) {
                return TRUE;
            }

            std::wstring procName;
            DWORD pid = 0;
            if (!ScreenWindowPicker::resolveRealWindowProcess(hwnd, procName, pid)) return TRUE;
            if (pid == 0 || pid == GetCurrentProcessId()) return TRUE;
            if (ScreenWindowPicker::isTools3000SuiteProcess(procName)) return TRUE;

            auto* list = reinterpret_cast<std::vector<WindowItem>*>(lParam);
            std::string u8Proc = WinUtils::wstringToUtf8(procName);
            std::string u8Title = WinUtils::wstringToUtf8(title);
            std::string u8Class = WinUtils::wstringToUtf8(clsStr);

            for (const auto& item : *list) {
                if (item.processName == u8Proc && item.title == u8Title) {
                    return TRUE;
                }
            }

            std::wstring exePathW = WinUtils::processPathFromPid(pid);
            if (exePathW.empty()) {
                exePathW = WinUtils::getProcessPathFromWindow(hwnd);
            }
            list->push_back({ hwnd, u8Title, u8Proc, u8Class, pid, std::move(exePathW) });
            return TRUE;
        }, reinterpret_cast<LPARAM>(&windows));

        json arr = json::array();
        for (const auto& w : windows) {
            const std::string iconDataUrl = extractWindowIconDataUrl(w.hwnd, w.exePathW);
            arr.push_back({
                {"title", w.title},
                {"processName", w.processName},
                {"windowClass", w.windowClass},
                {"pid", w.pid},
                {"exePath", WinUtils::wstringToUtf8(w.exePathW)},
                {"iconDataUrl", iconDataUrl}
            });
        }
        return {{"windows", std::move(arr)}};
    });

    registerHostHandler("window.startScreenPick", [extractWindowIconDataUrl, resolveExePathFromAppPaths](const json& params) -> json {
        uint32_t timeoutMs = 60000;
        if (params.is_object() && params.contains("timeoutMs") && params["timeoutMs"].is_number_unsigned()) {
            timeoutMs = params["timeoutMs"].get<uint32_t>();
        }
        const bool ok = ScreenWindowPicker::instance().start(
            [extractWindowIconDataUrl, resolveExePathFromAppPaths](const ScreenWindowPickResult& res) {
                std::wstring exePathW = (res.pid != 0) ? WinUtils::processPathFromPid(res.pid) : L"";
                if (exePathW.empty() && !res.processName.empty()) {
                    exePathW = resolveExePathFromAppPaths(WinUtils::utf8ToWstring(res.processName));
                }
                HWND matchedHwnd = nullptr;
                if (res.pid != 0) {
                    struct FindCtx {
                        DWORD targetPid = 0;
                        std::wstring targetTitle;
                        HWND best = nullptr;
                        HWND fallback = nullptr;
                    } ctx{res.pid, WinUtils::utf8ToWstring(res.title), nullptr, nullptr};
                    EnumWindows([](HWND hwnd, LPARAM lp) -> BOOL {
                        auto* c = reinterpret_cast<FindCtx*>(lp);
                        if (!IsWindowVisible(hwnd)) return TRUE;
                        DWORD wPid = 0;
                        GetWindowThreadProcessId(hwnd, &wPid);
                        if (wPid != c->targetPid) return TRUE;
                        if (!c->fallback) c->fallback = hwnd;
                        if (!c->targetTitle.empty() && WinUtils::getWindowTitle(hwnd) == c->targetTitle) {
                            c->best = hwnd;
                            return FALSE;
                        }
                        return TRUE;
                    }, reinterpret_cast<LPARAM>(&ctx));
                    matchedHwnd = ctx.best ? ctx.best : ctx.fallback;
                }
                const std::string iconDataUrl = extractWindowIconDataUrl(matchedHwnd, exePathW);
                MessageBridge::instance().pushEvent("window:screenPicked", {
                    {"success", true},
                    {"title", res.title},
                    {"processName", res.processName},
                    {"windowClass", res.windowClass},
                    {"pid", res.pid},
                    {"exePath", WinUtils::wstringToUtf8(exePathW)},
                    {"iconDataUrl", iconDataUrl}
                });
            },
            [](const std::string& reason) {
                MessageBridge::instance().pushEvent("window:screenPickCancelled", {
                    {"reason", reason}
                });
            },
            timeoutMs);
        return {{"success", ok}, {"active", ScreenWindowPicker::instance().isActive()}};
    });

    registerHostHandler("window.cancelScreenPick", [](const json& params) -> json {
        std::string reason = "cancelled";
        if (params.is_object() && params.contains("reason") && params["reason"].is_string()) {
            reason = params["reason"].get<std::string>();
        }
        const bool cancelled = ScreenWindowPicker::instance().cancel(reason);
        return {{"success", true}, {"cancelled", cancelled}};
    });

    // ── 通用轻量异步批量进程图标解析 (O(N) 单次进程快照 + App Paths 注册表兜底 + 有界 LRU 缓存) ──
    registerHostHandler("system.getProcessIcons", [resolveExePathFromAppPaths](const json& params) -> json {
        json iconsObj = json::object();
        json pathsObj = json::object();
        if (!params.is_object() || !params.contains("processNames") || !params["processNames"].is_array()) {
            return {{"success", true}, {"icons", std::move(iconsObj)}, {"paths", std::move(pathsObj)}};
        }

        constexpr size_t kMaxBatchCount = 64u;
        struct QueryItem {
            std::string rawName;
            std::wstring lowerName;
            std::wstring lowerWithExe;
            std::wstring resolvedPath;
            std::string iconDataUrl;
        };

        std::vector<QueryItem> items;
        std::unordered_set<std::wstring> needSnapshotLookup;
        items.reserve((std::min)(params["processNames"].size(), kMaxBatchCount));

        for (const auto& el : params["processNames"]) {
            if (items.size() >= kMaxBatchCount) break;
            if (!el.is_string()) continue;
            std::string raw = el.get<std::string>();
            size_t b = 0;
            while (b < raw.size() && std::isspace(static_cast<unsigned char>(raw[b]))) ++b;
            size_t e = raw.size();
            while (e > b && std::isspace(static_cast<unsigned char>(raw[e - 1]))) --e;
            raw = raw.substr(b, e - b);
            if (raw.empty()) continue;

            std::wstring wName = WinUtils::utf8ToWstring(raw);
            if (const size_t slash = wName.find_last_of(L"\\/"); slash != std::wstring::npos) {
                wName = wName.substr(slash + 1u);
            }
            std::wstring lower = WinUtils::toLower(wName);
            std::wstring lowerExe = lower;
            if (lowerExe.size() < 4u || lowerExe.rfind(L".exe") != lowerExe.size() - 4u) {
                lowerExe += L".exe";
            }

            QueryItem q{raw, lower, lowerExe, {}, {}};
            std::string cachedIcon;
            if (s_processIconCache.get(lowerExe, cachedIcon)) {
                q.iconDataUrl = std::move(cachedIcon);
                std::string cachedPathUtf8;
                if (s_processPathCache.get(lowerExe, cachedPathUtf8)) {
                    q.resolvedPath = WinUtils::utf8ToWstring(cachedPathUtf8);
                }
            } else {
                needSnapshotLookup.insert(lower);
                needSnapshotLookup.insert(lowerExe);
            }
            items.push_back(std::move(q));
        }

        // 1. O(N) 单次进程快照扫描，仅为目标进程解析 exe 完整路径
        std::unordered_map<std::wstring, std::wstring> snapshotPaths;
        if (!needSnapshotLookup.empty()) {
            HANDLE hSnap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if (hSnap != INVALID_HANDLE_VALUE) {
                PROCESSENTRY32W pe{};
                pe.dwSize = sizeof(pe);
                if (Process32FirstW(hSnap, &pe)) {
                    do {
                        const std::wstring exeLower = WinUtils::toLower(std::wstring(pe.szExeFile));
                        if (needSnapshotLookup.count(exeLower) > 0 &&
                            snapshotPaths.find(exeLower) == snapshotPaths.end()) {
                            std::wstring fullPath = WinUtils::processPathFromPid(pe.th32ProcessID);
                            if (!fullPath.empty()) {
                                snapshotPaths.emplace(exeLower, std::move(fullPath));
                            }
                        }
                    } while (Process32NextW(hSnap, &pe));
                }
                CloseHandle(hSnap);
            }
        }

        // 2. 合并快照结果 + App Paths / PATH 兜底，经 WinUtils 图标管线提取并写入有界缓存
        for (auto& q : items) {
            if (q.iconDataUrl.empty()) {
                if (auto it = snapshotPaths.find(q.lowerWithExe); it != snapshotPaths.end()) {
                    q.resolvedPath = it->second;
                } else if (auto it2 = snapshotPaths.find(q.lowerName); it2 != snapshotPaths.end()) {
                    q.resolvedPath = it2->second;
                }
                if (q.resolvedPath.empty()) {
                    q.resolvedPath = resolveExePathFromAppPaths(q.lowerName);
                }
                if (!q.resolvedPath.empty()) {
                    q.iconDataUrl = WinUtils::getFileTypeIconBase64(L".exe", false, q.resolvedPath);
                    if (!q.iconDataUrl.empty()) {
                        s_processIconCache.put(q.lowerWithExe, q.iconDataUrl);
                        s_processPathCache.put(q.lowerWithExe, WinUtils::wstringToUtf8(q.resolvedPath));
                    }
                }
            }
            if (!q.iconDataUrl.empty()) {
                iconsObj[q.rawName] = q.iconDataUrl;
            }
            if (!q.resolvedPath.empty()) {
                pathsObj[q.rawName] = WinUtils::wstringToUtf8(q.resolvedPath);
            }
        }

        return {
            {"success", true},
            {"icons", std::move(iconsObj)},
            {"paths", std::move(pathsObj)}
        };
    });

    registerHostHandler("picasaViewer.getStatus", [](const json&) -> json {
        return buildPicasaViewerStatusJson();
    });

    registerHostHandler("picasaViewer.updateSettings", [](const json& params) -> json {
        if (!params.is_object()) {
            return {{"success", false}, {"error", "invalid settings payload"}};
        }
        const bool hasZoom = params.contains("defaultZoomMode") && params["defaultZoomMode"].is_string();
        const bool hasWinMode = params.contains("defaultWindowMode") && params["defaultWindowMode"].is_string();
        if (!hasZoom && !hasWinMode) {
            return {{"success", false}, {"error", "defaultZoomMode or defaultWindowMode is required"}};
        }
        bool regOk = true;
        if (hasZoom) {
            const std::string normalized = normalizePicasaDefaultZoomMode(params["defaultZoomMode"].get<std::string>());
            regOk = writePicasaDefaultZoomToRegistry(normalized) && regOk;
            ConfigManager::instance().set<std::string>("/picasa_viewer/defaultZoomMode", normalized);
        }
        if (hasWinMode) {
            const std::string normalized = normalizePicasaDefaultWindowMode(params["defaultWindowMode"].get<std::string>());
            regOk = writePicasaDefaultWindowModeToRegistry(normalized) && regOk;
            ConfigManager::instance().set<std::string>("/picasa_viewer/defaultWindowMode", normalized);
        }
        const auto status = buildPicasaViewerStatusJson();
        MessageBridge::instance().pushEvent("picasa_viewer:stateChanged", status);
        return {
            {"success", regOk},
            {"error", regOk ? "" : "failed to persist viewer preference"},
            {"status", status}
        };
    });

    registerHostHandler("picasaViewer.associateAll", [](const json&) -> json {
        std::string error;
        if (!runPicasaViewerCliSync(L"--register-silent", error)) {
            LOG_ERROR("Picasa 图片查看器启用失败，无法完成文件关联: {}", error);
            return {{"success", false}, {"error", error}, {"status", buildPicasaViewerStatusJson()}};
        }
        ConfigManager::instance().set<bool>("/picasa_viewer/enabled", true);
        ConfigManager::instance().set<bool>("/plugins/picasa_viewer/enabled", true);
        const auto status = buildPicasaViewerStatusJson();
        LOG_INFO("Picasa 图片查看器已重新关联全部支持的图片格式: count={}",
                 status.value("registeredCount", 0));
        MessageBridge::instance().pushEvent("picasa_viewer:stateChanged", status);
        MessageBridge::instance().pushEvent("plugins:changed", {{"id", "picasa_viewer"}, {"enabled", true}});
        return {{"success", true}, {"status", status}};
    });

    registerHostHandler("picasaViewer.unassociateAll", [](const json&) -> json {
        std::string error;
        if (!runPicasaViewerCliSync(L"--unregister-silent", error)) {
            LOG_WARN("Picasa 图片查看器关闭时清理文件关联失败: {}", error);
            return {{"success", false}, {"error", error}, {"status", buildPicasaViewerStatusJson()}};
        }
        ConfigManager::instance().set<bool>("/picasa_viewer/enabled", false);
        ConfigManager::instance().set<bool>("/plugins/picasa_viewer/enabled", false);
        const auto status = buildPicasaViewerStatusJson();
        MessageBridge::instance().pushEvent("picasa_viewer:stateChanged", status);
        MessageBridge::instance().pushEvent("plugins:changed", {{"id", "picasa_viewer"}, {"enabled", false}});
        return {{"success", true}, {"status", status}};
    });

    registerHostHandler("picasaViewer.openFormatConfig", [](const json&) -> json {
        std::wstring args = L"--config";
        const std::wstring langArg = buildPicasaViewerLangArg();
        if (!langArg.empty()) {
            args += L" " + langArg;
        }
        std::string error;
        const bool ok = launchPicasaViewerConfigAndWatch(args, error);
        return {{"success", ok}, {"error", error}};
    });

    registerHostHandler("picasaViewer.openDefaultApps", [](const json&) -> json {
        HINSTANCE hInst = ShellExecuteW(
            nullptr, L"open",
            L"ms-settings:defaultapps?registeredAppUser=Tools3000%20Picasa%20Viewer",
            nullptr, nullptr, SW_SHOWNORMAL);
        if (reinterpret_cast<INT_PTR>(hInst) <= 32) {
            hInst = ShellExecuteW(
                nullptr, L"open", L"ms-settings:defaultapps", nullptr, nullptr, SW_SHOWNORMAL);
        }
        const bool ok = reinterpret_cast<INT_PTR>(hInst) > 32;
        return {{"success", ok}, {"error", ok ? "" : "failed to open Windows default apps settings"}};
    });

    registerHostHandler("picasaViewer.launchViewer", [](const json&) -> json {
        const std::wstring langArg = buildPicasaViewerLangArg();
        std::string error;
        const bool ok = launchPicasaViewerDetached(langArg, error);
        return {{"success", ok}, {"error", error}};
    });

    LOG_INFO("内置核心 IPC 处理器注册完成（含性能监控、配置管理、系统信息、窗口枚举）");
}

}  // namespace tools3000::core
