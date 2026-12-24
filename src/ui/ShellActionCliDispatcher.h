#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ShellActionCliDispatcher.h — Windows 资源管理器右键菜单受控 CLI 动作调度器
//
// 职责:
//   - 统一解析与分发由资源管理器右键菜单触发的 4 类命令行动作：
//     --search-folder / --quicklook / --dialog-add-favorite / --picasa-open
//   - 复用 ShellIntegrationManager::normalizeShellTargetPath 防御盘符根 "D:\" 转义坑
//   - 严守搜索服务 DEMAND_START 契约（仅在用户显式触发 search_folder 时按需拉起搜索窗）
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_SHELLACTIONCLIDISPATCHER_H
#define TOOLS3000_UI_SHELLACTIONCLIDISPATCHER_H

#include "core/events/EventBus.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/stats/StatsManager.h"
#include "core/utils/ShellIntegrationManager.h"
#include "core/utils/WinUtils.h"
#include "ui/NativeUiHostClient.h"
#include "ui/QuickLookWindow.h"

#include <windows.h>
#include <filesystem>
#include <optional>
#include <string>
#include <string_view>
#include <utility>

namespace tools3000::ui {

inline constexpr wchar_t kShellActionBroadcastName[] = L"Tools3000_ShellAction_Request";
inline constexpr wchar_t kShellActionCliFileName[] = L"cli_shell_action.json";

template <typename ArgExtractorFn>
inline std::optional<std::pair<std::string, std::wstring>> extractCliShellActionArg(ArgExtractorFn&& extractNamedArg) {
    if (const auto dir = extractNamedArg(L"--search-folder"); dir.has_value() && !dir->empty()) {
        return std::make_pair(std::string("search_folder"), *dir);
    }
    if (const auto path = extractNamedArg(L"--quicklook"); path.has_value() && !path->empty()) {
        return std::make_pair(std::string("quicklook"), *path);
    }
    if (const auto fav = extractNamedArg(L"--dialog-add-favorite"); fav.has_value() && !fav->empty()) {
        return std::make_pair(std::string("dialog_add_favorite"), *fav);
    }
    if (const auto img = extractNamedArg(L"--picasa-open"); img.has_value() && !img->empty()) {
        return std::make_pair(std::string("picasa_open"), *img);
    }
    return std::nullopt;
}

inline void dispatchShellContextAction(const std::string& action, const std::wstring& rawTargetPath) {
    const std::wstring normPath = tools3000::core::ShellIntegrationManager::normalizeShellTargetPath(rawTargetPath);
    if (normPath.empty()) return;
    const std::string pathUtf8 = tools3000::core::WinUtils::wstringToUtf8(normPath);

    if (action == "search_folder") {
        if (!NativeUiHostClient::isGpuiHostAvailable()) return;
        auto& gpui = NativeUiHostClient::gpuiInstance();
        if (gpui.ensureConnected(4000)) {
            gpui.grantForegroundToHost();
            gpui.sendCommand("search", "show", {
                {"initialQuery", ""},
                {"folderScope", pathUtf8},
                {"syncFolderScope", true}
            });
        }
        return;
    }
    if (action == "quicklook") {
        QuickLookWindow::instance().show(normPath);
        return;
    }
    if (action == "dialog_add_favorite") {
        const auto resp = tools3000::core::MessageBridge::instance().invokeHandler(
            "dialog.addFavorite", nlohmann::json{{"path", pathUtf8}});
        const bool ok = resp.is_object() && resp.value("success", false);
        const bool zh = tools3000::core::isUiLanguageChinese();
        if (ok) {
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::trWCstrFor(zh, L"已添加到对话框常用收藏", L"Added to Dialog Favorites")
            });
        }
        return;
    }
    if (action == "picasa_open") {
        const auto exeDir = tools3000::core::WinUtils::getExePath().parent_path();
        std::filesystem::path viewerExe = exeDir / L"Tools3000_Picasa_Viewer.exe";
        if (GetFileAttributesW(viewerExe.c_str()) == INVALID_FILE_ATTRIBUTES) {
            viewerExe = exeDir / L"Tools3000_Viewer.exe";
        }
        if (GetFileAttributesW(viewerExe.c_str()) != INVALID_FILE_ATTRIBUTES) {
            std::wstring cmdLine = L"\"" + viewerExe.wstring() + L"\" \"" + normPath + L"\"";
            STARTUPINFOW si{};
            si.cb = sizeof(si);
            PROCESS_INFORMATION pi{};
            if (CreateProcessW(viewerExe.c_str(), cmdLine.data(), nullptr, nullptr, FALSE,
                               0, nullptr, exeDir.c_str(), &si, &pi)) {
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
                tools3000::core::StatsManager::instance().recordFeatureUsage("use_pv");
                return;
            }
        }
        (void)tools3000::core::MessageBridge::instance().invokeHandler("picasaViewer.launchViewer", nlohmann::json::object());
    }
}

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_SHELLACTIONCLIDISPATCHER_H
