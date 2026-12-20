#include "search/SearchInteractionHandlers.h"
#include "search/BrowserBookmarkIndex.h"
#include "search/SystemCommandCatalog.h"

#include "core/config/ConfigManager.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/ipc/FileInteractionHandlers.h"
#include "core/ipc/MessageBridge.h"
#include "core/utils/PathOperations.h"
#include "core/utils/ShellContextMenuService.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <shellapi.h>
#include <algorithm>
#include <atomic>
#include <cwctype>
#include <filesystem>
#include <string>
#include <string_view>

namespace tools3000::search {
using tools3000::core::json;

namespace {

bool startsWithAsciiIgnoreCase(std::wstring_view text, std::wstring_view lowerPrefix) noexcept {
    if (text.size() < lowerPrefix.size()) return false;
    for (size_t i = 0; i < lowerPrefix.size(); ++i) {
        const wchar_t ch = (text[i] == L'/')
            ? L'\\'
            : ((text[i] >= L'A' && text[i] <= L'Z') ? static_cast<wchar_t>(text[i] + 32) : text[i]);
        if (ch != lowerPrefix[i]) return false;
    }
    return true;
}

bool isSafeAppsFolderUri(std::wstring_view wpath) noexcept {
    if (!startsWithAsciiIgnoreCase(wpath, L"shell:appsfolder")) {
        return false;
    }
    if (wpath.size() > 16 && wpath[16] != L'\\' && wpath[16] != L'/') {
        return false;
    }
    for (wchar_t ch : wpath) {
        if (ch < 0x20) return false;
    }
    return true;
}

bool isMissingLocalPathTarget(const std::wstring& wpath) noexcept {
    if (wpath.empty() || startsWithAsciiIgnoreCase(wpath, L"shell:")) {
        return false;
    }
    const DWORD attrs = GetFileAttributesW(wpath.c_str());
    if (attrs != INVALID_FILE_ATTRIBUTES) {
        return false;
    }
    const DWORD err = GetLastError();
    return err == ERROR_FILE_NOT_FOUND ||
           err == ERROR_PATH_NOT_FOUND ||
           err == ERROR_INVALID_DRIVE ||
           err == ERROR_NOT_READY ||
           err == ERROR_BAD_NETPATH ||
           err == ERROR_BAD_NET_NAME ||
           err == ERROR_DEV_NOT_EXIST;
}

json makeFileNotFoundError() {
    return {
        {"success", false},
        {"errorCode", "FILE_NOT_FOUND"},
        {"error", "FILE_NOT_FOUND"}
    };
}

bool executeShellAppsUri(const std::wstring& uri, const wchar_t* verb) noexcept {
    if (verb == nullptr || _wcsicmp(verb, L"open") == 0) {
        return tools3000::core::WinUtils::openProgram(uri);
    }
    if (_wcsicmp(verb, L"runas") == 0) {
        return tools3000::core::WinUtils::openFileAsAdmin(uri);
    }
    SHELLEXECUTEINFOW sei{};
    sei.cbSize = sizeof(sei);
    sei.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_ASYNCOK;
    sei.lpVerb = verb;
    sei.lpFile = uri.c_str();
    sei.nShow = SW_SHOWNORMAL;
    return ShellExecuteExW(&sei) != FALSE;
}

std::string extractSearchRequestPath(const json& params) {
    return params.value("filepath", params.value("path", ""));
}

bool isCommandSchemeUri(std::string_view path) noexcept {
    return path.size() >= 6 &&
           (path[0] == 'c' || path[0] == 'C') &&
           (path[1] == 'm' || path[1] == 'M') &&
           (path[2] == 'd' || path[2] == 'D') &&
           path[3] == ':' && path[4] == '/' && path[5] == '/';
}

bool isSystemCommandRequest(const json& params, std::string_view path, std::string& outCommandId) {
    const bool explicitType = params.is_object() && params.value("resultType", "") == "command";
    const bool schemeMatch = isCommandSchemeUri(path);
    if (!explicitType && !schemeMatch) {
        return false;
    }
    if (params.is_object() && params.contains("commandId") && params["commandId"].is_string()) {
        outCommandId = params["commandId"].get<std::string>();
    }
    if (outCommandId.empty() && schemeMatch) {
        outCommandId = SystemCommandCatalog::extractCommandIdFromUri(path);
    }
    return true;
}

json executeWhitelistedSystemCommandResponse(const std::string& commandId, bool asAdmin) {
    if (commandId.empty() || SystemCommandCatalog::findById(commandId) == nullptr) {
        return {{"success", false}, {"error", "unknown command"}};
    }
    const bool ok = SystemCommandCatalog::executeWhitelistedCommand(commandId, asAdmin);
    return {{"success", ok}};
}

std::atomic<bool> g_searchWindowPinned{false};

HWND activeGpuiSearchWindow() noexcept {
    HWND hwnd = FindWindowW(nullptr, L"Tools3000 搜索");
    return (hwnd && IsWindow(hwnd)) ? hwnd : nullptr;
}

}  // namespace

void registerSearchInteractionHandlers(tools3000::core::MessageBridge& bridge) {
    tools3000::core::registerFileInteractionHandlers(bridge, "search", "path is empty", true);

    bridge.registerHandler("search.openFile", [](const json& params) -> json {
        const std::string path = extractSearchRequestPath(params);
        const std::string launchArgs = params.is_object()
            ? params.value("launchArgs", params.value("args", std::string{}))
            : std::string{};
        std::string commandId;
        if (isSystemCommandRequest(params, path, commandId)) {
            return executeWhitelistedSystemCommandResponse(commandId, false);
        }
        if (path.empty()) return {{"success", false}, {"error", "path is empty"}};
        const std::wstring wpath = tools3000::core::WinUtils::utf8ToWstring(path);
        if (BrowserBookmarkIndex::isSafeHttpUrl(path)) {
            return {{"success", tools3000::core::WinUtils::openUrl(wpath)}};
        }
        if (isSafeAppsFolderUri(wpath)) {
            return {{"success", executeShellAppsUri(wpath, nullptr)}};
        }
        if (isMissingLocalPathTarget(wpath)) {
            return makeFileNotFoundError();
        }
        if (!launchArgs.empty()) {
            const std::wstring wargs = tools3000::core::WinUtils::utf8ToWstring(launchArgs);
            const std::wstring wdir = std::filesystem::path(wpath).parent_path().wstring();
            SHELLEXECUTEINFOW sei{};
            sei.cbSize = sizeof(sei);
            sei.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_ASYNCOK;
            sei.lpVerb = L"open";
            sei.lpFile = wpath.c_str();
            sei.lpParameters = wargs.c_str();
            sei.lpDirectory = wdir.empty() ? nullptr : wdir.c_str();
            sei.nShow = SW_SHOWNORMAL;
            return {{"success", ShellExecuteExW(&sei) != FALSE}};
        }
        return {{"success", tools3000::core::WinUtils::openFile(wpath)}};
    });

    bridge.registerHandler("search.openFileAsAdmin", [](const json& params) -> json {
        const std::string path = extractSearchRequestPath(params);
        const std::string launchArgs = params.is_object()
            ? params.value("launchArgs", params.value("args", std::string{}))
            : std::string{};
        std::string commandId;
        if (isSystemCommandRequest(params, path, commandId)) {
            return executeWhitelistedSystemCommandResponse(commandId, true);
        }
        if (path.empty()) return {{"success", false}, {"error", "path is empty"}};
        const std::wstring wpath = tools3000::core::WinUtils::utf8ToWstring(path);
        if (BrowserBookmarkIndex::isSafeHttpUrl(path)) {
            return {{"success", tools3000::core::WinUtils::openUrl(wpath)}};
        }
        if (isSafeAppsFolderUri(wpath)) {
            const bool ok = executeShellAppsUri(wpath, L"runas") || executeShellAppsUri(wpath, nullptr);
            return {{"success", ok}};
        }
        if (isMissingLocalPathTarget(wpath)) {
            return makeFileNotFoundError();
        }
        if (!launchArgs.empty()) {
            const std::wstring wargs = tools3000::core::WinUtils::utf8ToWstring(launchArgs);
            const std::wstring wdir = std::filesystem::path(wpath).parent_path().wstring();
            SHELLEXECUTEINFOW sei{};
            sei.cbSize = sizeof(sei);
            sei.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_ASYNCOK;
            sei.lpVerb = L"runas";
            sei.lpFile = wpath.c_str();
            sei.lpParameters = wargs.c_str();
            sei.lpDirectory = wdir.empty() ? nullptr : wdir.c_str();
            sei.nShow = SW_SHOWNORMAL;
            return {{"success", ShellExecuteExW(&sei) != FALSE}};
        }
        return {{"success", tools3000::core::WinUtils::openFileAsAdmin(wpath)}};
    });

    bridge.registerHandler("search.openFolder", [](const json& params) -> json {
        const std::string path = extractSearchRequestPath(params);
        std::string ignoredCmd;
        if (isSystemCommandRequest(params, path, ignoredCmd)) {
            return {{"success", false}, {"error", "not applicable to system command"}};
        }
        if (path.empty()) return {{"success", false}, {"error", "path is empty"}};
        const std::wstring wpath = tools3000::core::WinUtils::utf8ToWstring(path);
        if (BrowserBookmarkIndex::isSafeHttpUrl(path)) {
            return {{"success", tools3000::core::WinUtils::openUrl(wpath)}};
        }
        if (isSafeAppsFolderUri(wpath)) {
            const std::wstring appsFolderRoot = L"shell:AppsFolder";
            return {{"success", executeShellAppsUri(appsFolderRoot, L"open")}};
        }
        if (isMissingLocalPathTarget(wpath)) {
            return makeFileNotFoundError();
        }
        return {{"success", tools3000::core::WinUtils::revealItemInFolder(wpath)}};
    });

    bridge.registerHandler("search.showFileProperties", [](const json& params) -> json {
        const std::string path = extractSearchRequestPath(params);
        std::string ignoredCmd;
        if (isSystemCommandRequest(params, path, ignoredCmd)) {
            return {{"success", false}, {"error", "not applicable to system command"}};
        }
        if (path.empty()) return {{"success", false}, {"error", "path is empty"}};
        const std::wstring wpath = tools3000::core::WinUtils::utf8ToWstring(path);
        if (isMissingLocalPathTarget(wpath)) {
            return makeFileNotFoundError();
        }
        return {{"success", tools3000::core::WinUtils::showFileProperties(wpath)}};
    });

    bridge.registerHandler("search.openWithNotepad", [](const json& params) -> json {
        const std::string path = extractSearchRequestPath(params);
        std::string ignoredCmd;
        if (isSystemCommandRequest(params, path, ignoredCmd)) {
            return {{"success", false}, {"error", "not applicable to system command"}};
        }
        if (path.empty()) return {{"success", false}, {"error", "path is empty"}};
        const std::wstring wpath = tools3000::core::WinUtils::utf8ToWstring(path);
        if (isMissingLocalPathTarget(wpath)) {
            return makeFileNotFoundError();
        }
        return {{"success", tools3000::core::WinUtils::openWithNotepad(wpath)}};
    });

    bridge.registerHandler("search.copyFile", [](const json& params) -> json {
        const std::string path = extractSearchRequestPath(params);
        std::string ignoredCmd;
        if (isSystemCommandRequest(params, path, ignoredCmd)) {
            return {{"success", false}, {"error", "not applicable to system command"}};
        }
        if (path.empty()) return {{"success", false}, {"error", "path is empty"}};
        const std::wstring wpath = tools3000::core::WinUtils::utf8ToWstring(path);
        if (isMissingLocalPathTarget(wpath)) {
            return makeFileNotFoundError();
        }
        std::error_code ec;
        const bool isGif = !std::filesystem::is_directory(wpath, ec) &&
                           tools3000::core::WinUtils::toLower(std::filesystem::path(wpath).extension().wstring()) == L".gif";
        const bool ok = isGif
            ? (tools3000::core::WinUtils::copyGifToClipboard(wpath) || tools3000::core::WinUtils::copyFileToClipboard(wpath))
            : tools3000::core::WinUtils::copyFileToClipboard(wpath);
        return {{"success", ok}};
    });

    bridge.registerHandler("search.renamePath", [](const json& params) -> json {
        const std::string oldPath = params.value("oldPath", params.value("path", ""));
        std::string ignoredCmd;
        if (isSystemCommandRequest(params, oldPath, ignoredCmd)) {
            return {{"success", false}, {"error", "not applicable to system command"}};
        }
        const std::string newName = params.value("newName", params.value("name", ""));
        if (oldPath.empty() || newName.empty()) {
            return {{"success", false}, {"error", "invalid parameters"}};
        }
        const std::wstring wOldPath = tools3000::core::WinUtils::utf8ToWstring(oldPath);
        if (isMissingLocalPathTarget(wOldPath)) {
            return makeFileNotFoundError();
        }
        const auto result = tools3000::core::renamePathWithinParent(
            wOldPath, tools3000::core::WinUtils::utf8ToWstring(newName));
        if (!result.success) return {{"success", false}, {"error", result.error}};
        return {
            {"success", true},
            {"newPath", tools3000::core::WinUtils::wstringToUtf8(result.newPath.wstring())},
            {"newName", newName}
        };
    });

    bridge.registerHandler("search.showShellContextMenu", [](const json& params) -> json {
        const std::string path = extractSearchRequestPath(params);
        std::string ignoredCmd;
        if (isSystemCommandRequest(params, path, ignoredCmd)) {
            return {{"success", false}, {"error", "not applicable to system command"}};
        }
        if (path.empty()) return {{"success", false}, {"error", "path is empty"}};
        const std::wstring wpath = tools3000::core::WinUtils::utf8ToWstring(path);
        if (isMissingLocalPathTarget(wpath)) {
            return makeFileNotFoundError();
        }
        const bool started = tools3000::core::ShellContextMenuService::instance().showAsync(
            wpath, params.value("x", -1), params.value("y", -1),
            params.value("extended", false));
        return {{"success", started}, {"busy", !started}};
    });

    bridge.registerHandler("search.resetPlacement", [](const json&) -> json {
        auto& config = tools3000::core::ConfigManager::instance();
        config.set<bool>("/search/windowMaximized", false);
        config.set<int>("/search/windowWidth", 760);
        config.set<int>("/search/windowHeight", 520);
        config.set<int>("/search/windowX", -99999);
        config.set<int>("/search/windowY", -99999);
        return {{"success", true}, {"maximized", false}};
    });
    if (!bridge.hasHandler("search.getMaximized")) {
        bridge.registerHandler("search.getMaximized", [](const json&) -> json {
            auto& config = tools3000::core::ConfigManager::instance();
            return {{"success", true}, {"maximized", config.get<bool>("/search/windowMaximized", false)}};
        });
    }
    if (!bridge.hasHandler("search.setMaximized")) {
        bridge.registerHandler("search.setMaximized", [](const json& params) -> json {
            const bool maximized = params.value("maximized", false);
            tools3000::core::ConfigManager::instance().set<bool>("/search/windowMaximized", maximized);
            return {{"success", true}, {"maximized", maximized}};
        });
    }
    if (!bridge.hasHandler("search.toggleMaximized")) {
        bridge.registerHandler("search.toggleMaximized", [](const json&) -> json {
            auto& config = tools3000::core::ConfigManager::instance();
            const bool next = !config.get<bool>("/search/windowMaximized", false);
            config.set<bool>("/search/windowMaximized", next);
            return {{"success", true}, {"maximized", next}};
        });
    }
    bridge.registerHandler("search.setPinned", [](const json& params) -> json {
        const bool pinned = params.value("pinned", false);
        g_searchWindowPinned.store(pinned, std::memory_order_release);
        const HWND hwnd = activeGpuiSearchWindow();
        if (hwnd && IsWindow(hwnd)) {
            tools3000::core::MainThreadDispatcher::instance().post([hwnd, pinned]() {
                if (!IsWindow(hwnd)) return;
                SetWindowPos(hwnd, pinned ? HWND_TOPMOST : HWND_NOTOPMOST, 0, 0, 0, 0,
                             SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            });
        }
        return {{"success", true}, {"pinned", pinned}};
    });
    bridge.registerHandler("search.isPinned", [](const json&) -> json {
        return {{"pinned", g_searchWindowPinned.load(std::memory_order_acquire)}};
    });
}

}  // namespace tools3000::search
