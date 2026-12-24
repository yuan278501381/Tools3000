#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// DataDirMigrationRpc.h — 自定义数据目录迁移 RPC 处理器与宿主启动接线助手
//
// 职责:
//   1. 早期 wWinMain --migrate-data-dir <job.json> 独立冷迁移入口分发（零锁零单实例）
//   2. 注册 system.browseDataDirTarget / system.inspectDataDirTarget / system.migrateDataDir
//   3. 启动后一次性消费迁移结果文件并检测离线回退态，通过 ToastOverlay 温和提示用户
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_DATADIRMIGRATIONRPC_H
#define TOOLS3000_UI_DATADIRMIGRATIONRPC_H

#include "core/config/ConfigManager.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/utils/DataDirMigrationManager.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/WinUtils.h"
#include "ui/ToastOverlay.h"

#include <windows.h>
#include <shellapi.h>

#include <filesystem>
#include <optional>
#include <string>
#include <string_view>

namespace tools3000::ui {

namespace data_dir_rpc_detail {

inline std::string localizedUiText(const char* zh, const char* en) {
    const auto lang = tools3000::core::UiI18n::getEffectiveLanguage();
    return (lang == tools3000::core::UiLanguage::ZhCN ||
            lang == tools3000::core::UiLanguage::ZhTW)
        ? std::string(zh)
        : std::string(en);
}

inline std::optional<std::filesystem::path> parseMigrateJobArgFromCmdLine() {
    int argc = 0;
    LPWSTR* argv = CommandLineToArgvW(GetCommandLineW(), &argc);
    if (!argv) {
        return std::nullopt;
    }
    std::optional<std::filesystem::path> found;
    constexpr std::wstring_view kPrefix = L"--migrate-data-dir=";
    for (int i = 1; i < argc; ++i) {
        if (!argv[i]) continue;
        const std::wstring_view arg(argv[i]);
        if (_wcsicmp(argv[i], L"--migrate-data-dir") == 0) {
            if (i + 1 < argc && argv[i + 1] && argv[i + 1][0] != L'\0') {
                found = std::filesystem::path(argv[i + 1]);
            } else {
                found = std::filesystem::path{};
            }
            break;
        }
        if (arg.size() >= kPrefix.size() &&
            _wcsnicmp(arg.data(), kPrefix.data(), kPrefix.size()) == 0) {
            found = std::filesystem::path(std::wstring(arg.substr(kPrefix.size())));
            break;
        }
    }
    LocalFree(argv);
    return found;
}

}  // namespace data_dir_rpc_detail

/// wWinMain 最早期调用：检测到 --migrate-data-dir 时跳过单实例互斥锁、日志与插件，直接执行冷迁移并退出
inline std::optional<int> tryRunDataDirMigrationWorkerFromCmdLine() {
    const auto jobPath = data_dir_rpc_detail::parseMigrateJobArgFromCmdLine();
    if (!jobPath.has_value()) {
        return std::nullopt;
    }
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    return tools3000::core::DataDirMigrationManager::runWorkerFromJobFile(*jobPath);
}

/// 注册自定义数据目录浏览、预检与冷迁移异步宿主 RPC 处理器
inline void registerDataDirMigrationRpcHandlers(HWND msgHwnd, UINT_PTR exitTimerId) {
    using tools3000::core::ConfigManager;
    using tools3000::core::DataDirInspectInput;
    using tools3000::core::DataDirMigrationJob;
    using tools3000::core::DataDirMigrationManager;
    using tools3000::core::FileDialogMode;
    using tools3000::core::FileDialogRequest;
    using tools3000::core::MainThreadDispatcher;
    using tools3000::core::MessageBridge;
    using tools3000::core::OutOfProcessFileDialog;
    using tools3000::core::WinUtils;
    using tools3000::core::json;

    auto& bridge = MessageBridge::instance();

    bridge.registerAsyncHostHandler("system.browseDataDirTarget", [](const json& params) -> json {
        FileDialogRequest req{};
        req.mode = FileDialogMode::PickFolder;
        req.title = tools3000::core::trW(L"选择保存目录", L"Select Save Directory");
        req.dontAddToRecent = true;

        std::error_code ec;
        const std::string initialUtf8 = params.is_object()
            ? params.value("initialPath", std::string{})
            : std::string{};
        if (!initialUtf8.empty()) {
            const auto initialPath = WinUtils::utf8ToPath(initialUtf8);
            if (std::filesystem::is_directory(initialPath, ec) && !ec) {
                req.initialDirectory = initialPath;
            }
        }
        if (req.initialDirectory.empty()) {
            const auto curParent = WinUtils::getAppDataDirectory().parent_path();
            if (!curParent.empty() && std::filesystem::is_directory(curParent, ec) && !ec) {
                req.initialDirectory = curParent;
            }
        }

        const auto res = OutOfProcessFileDialog::show(req);
        if (!res.accepted || res.selectedPath.empty()) {
            return {
                {"success", false},
                {"cancelled", true},
                {"path", ""},
                {"inspection", nullptr},
            };
        }

        DataDirInspectInput input{};
        input.currentDir = WinUtils::getAppDataDirectory();
        input.rawTargetDir = res.selectedPath;
        input.isPortable = WinUtils::isPortableMode();
        input.defaultDir = WinUtils::getDefaultStandardDataDirectory();
        input.exeDir = WinUtils::getExeDirectory();
        input.resetToDefault = false;

        const auto inspected = DataDirMigrationManager::inspectTarget(input);
        return {
            {"success", true},
            {"cancelled", false},
            {"path", WinUtils::pathToUtf8(res.selectedPath)},
            {"inspection", DataDirMigrationManager::inspectResultToJson(inspected)},
        };
    });

    bridge.registerAsyncHostHandler("system.inspectDataDirTarget", [](const json& params) -> json {
        const bool resetToDefault = params.is_object() && params.value("resetToDefault", false);
        const std::string rawPathUtf8 = params.is_object()
            ? params.value("path", std::string{})
            : std::string{};

        const auto defaultDir = WinUtils::getDefaultStandardDataDirectory();
        DataDirInspectInput input{};
        input.currentDir = WinUtils::getAppDataDirectory();
        input.rawTargetDir = resetToDefault ? defaultDir : WinUtils::utf8ToPath(rawPathUtf8);
        input.isPortable = WinUtils::isPortableMode();
        input.defaultDir = defaultDir;
        input.exeDir = WinUtils::getExeDirectory();
        input.resetToDefault = resetToDefault;

        return DataDirMigrationManager::inspectResultToJson(
            DataDirMigrationManager::inspectTarget(input));
    });

    bridge.registerAsyncHostHandler("system.migrateDataDir", [msgHwnd, exitTimerId](const json& params) -> json {
        const std::string mode = params.is_object()
            ? params.value("mode", std::string{"migrate"})
            : std::string{"migrate"};
        const std::string targetPathUtf8 = params.is_object()
            ? params.value("targetPath", std::string{})
            : std::string{};

        if (mode != "migrate" && mode != "adopt" && mode != "reset_default") {
            return {
                {"success", false},
                {"error", "invalid_mode"},
                {"errorMessage", data_dir_rpc_detail::localizedUiText(
                    "不支持的数据目录迁移模式",
                    "Unsupported data directory migration mode")},
            };
        }

        const bool isReset = (mode == "reset_default");
        const auto defaultDir = WinUtils::getDefaultStandardDataDirectory();

        DataDirInspectInput input{};
        input.currentDir = WinUtils::getAppDataDirectory();
        input.rawTargetDir = isReset ? defaultDir : WinUtils::utf8ToPath(targetPathUtf8);
        input.isPortable = WinUtils::isPortableMode();
        input.defaultDir = defaultDir;
        input.exeDir = WinUtils::getExeDirectory();
        input.resetToDefault = isReset;

        const auto inspected = DataDirMigrationManager::inspectTarget(input);

        std::filesystem::path effectiveTarget;
        if (mode == "adopt") {
            const bool hardSafetyPassed = inspected.ok || inspected.reason == "insufficient_space";
            if (!hardSafetyPassed || !inspected.canAdopt || inspected.adoptDir.empty()) {
                return {
                    {"success", false},
                    {"error", inspected.reason.empty() ? "cannot_adopt" : inspected.reason},
                    {"errorMessage", !inspected.reasonMessage.empty()
                        ? inspected.reasonMessage
                        : data_dir_rpc_detail::localizedUiText(
                            "目标目录中未检测到可直接沿用的 Tools3000 配置数据",
                            "No adoptable Tools3000 configuration found in the target directory")},
                };
            }
            effectiveTarget = inspected.adoptDir;
        } else {
            if (!inspected.ok || !inspected.canMigrate || inspected.effectiveTargetDir.empty()) {
                return {
                    {"success", false},
                    {"error", inspected.reason.empty() ? "validation_failed" : inspected.reason},
                    {"errorMessage", inspected.reasonMessage},
                };
            }
            effectiveTarget = inspected.effectiveTargetDir;
        }

        // 先将内存配置刷盘，确保冷迁移复制到最新配置
        (void)ConfigManager::instance().flush();

        const auto exePath = WinUtils::getExePath();
        const auto resultPath = DataDirMigrationManager::defaultResultFilePath();
        const auto jobPath = resultPath.parent_path() /
            (L"Tools3000_migrate_" + std::to_wstring(GetCurrentProcessId()) + L".json");

        DataDirMigrationJob job{};
        job.mode = mode;
        job.sourceDir = inspected.currentDir;
        job.targetDir = effectiveTarget;
        job.parentPid = GetCurrentProcessId();
        job.relaunchExe = exePath;
        job.cleanupSource = (mode != "adopt");
        job.waitForParent = true;
        job.resultFilePath = resultPath;

        if (!DataDirMigrationManager::writeJobFile(jobPath, job)) {
            return {
                {"success", false},
                {"error", "job_write_failed"},
                {"errorMessage", data_dir_rpc_detail::localizedUiText(
                    "写入迁移任务描述文件失败",
                    "Failed to write migration job file")},
            };
        }

        DWORD spawnErr = ERROR_SUCCESS;
        if (!DataDirMigrationManager::spawnMigrationWorker(exePath, jobPath, &spawnErr)) {
            std::error_code rmEc;
            std::filesystem::remove(jobPath, rmEc);
            LOG_ERROR("拉起自定义数据目录冷迁移子进程失败: err={}", spawnErr);
            return {
                {"success", false},
                {"error", "worker_spawn_failed"},
                {"errorMessage", data_dir_rpc_detail::localizedUiText(
                    "启动后台迁移进程失败，原数据目录未作任何修改",
                    "Failed to launch migration worker; original data directory was not modified")},
            };
        }

        LOG_INFO("已发起自定义数据目录冷迁移: mode={}, source={}, target={}",
                 mode,
                 WinUtils::pathToUtf8(job.sourceDir),
                 WinUtils::pathToUtf8(effectiveTarget));

        // 150ms 后通过主消息窗口既有退出定时器触发优雅关闭，确保本次 RPC 响应完整送达前端
        if (msgHwnd && IsWindow(msgHwnd)) {
            (void)MainThreadDispatcher::instance().post([msgHwnd, exitTimerId]() {
                if (msgHwnd && IsWindow(msgHwnd)) {
                    SetTimer(msgHwnd, exitTimerId, 150, nullptr);
                }
            });
        }

        return {
            {"success", true},
            {"relaunching", true},
            {"effectiveTargetDir", WinUtils::pathToUtf8(effectiveTarget)},
        };
    });
}

/// 启动后消费一次性迁移结果文件或检测自定义目录离线回退，记录结构化日志并弹出温和 Toast 通知
inline void notifyDataDirMigrationOrFallbackOnStartup() {
    using tools3000::core::DataDirMigrationManager;
    using tools3000::core::MainThreadDispatcher;
    using tools3000::core::WinUtils;

    const auto resultPath = DataDirMigrationManager::defaultResultFilePath();
    std::error_code ec;
    if (std::filesystem::is_regular_file(resultPath, ec) && !ec) {
        const auto res = DataDirMigrationManager::readResultFile(resultPath);
        std::filesystem::remove(resultPath, ec);
        if (res.has_value()) {
            const std::string targetUtf8 = res->targetDir.empty()
                ? std::string{}
                : WinUtils::pathToUtf8(res->targetDir);
            if (res->ok) {
                LOG_INFO("自定义数据目录冷迁移完成: mode={}, target={}, files={}, bytes={}",
                         res->mode, targetUtf8, res->copiedFiles, res->copiedBytes);
                if (!WinUtils::isAutomatedTestEnvironment()) {
                    std::string toastMsg;
                    if (res->mode == "reset_default") {
                        toastMsg = data_dir_rpc_detail::localizedUiText(
                            "已恢复默认数据目录",
                            "Restored default data directory");
                    } else if (res->mode == "adopt") {
                        toastMsg = data_dir_rpc_detail::localizedUiText(
                            "已切换至已有数据目录: ",
                            "Switched to existing data directory: ") + targetUtf8;
                    } else {
                        toastMsg = data_dir_rpc_detail::localizedUiText(
                            "数据目录已迁移至: ",
                            "Data directory migrated to: ") + targetUtf8;
                    }
                    (void)MainThreadDispatcher::instance().postDeferred([toastMsg]() {
                        ToastOverlay::instance().showToast(toastMsg);
                    });
                }
            } else {
                LOG_WARN("自定义数据目录冷迁移失败: mode={}, errorCode={}, error={}",
                         res->mode, res->errorCode, res->errorMessage);
                if (!WinUtils::isAutomatedTestEnvironment()) {
                    const std::string toastMsg = data_dir_rpc_detail::localizedUiText(
                        "数据目录迁移未完成，已保留原目录",
                        "Data directory migration failed; original directory preserved");
                    (void)MainThreadDispatcher::instance().postDeferred([toastMsg]() {
                        ToastOverlay::instance().showToast(toastMsg);
                    });
                }
            }
            return;
        }
    }

    if (!WinUtils::isPortableMode() && WinUtils::isCustomDataDirectoryFallbackActive()) {
        const auto configured = WinUtils::readConfiguredCustomDataDirectory();
        const std::string configuredUtf8 = configured.has_value()
            ? WinUtils::pathToUtf8(*configured)
            : std::string{};
        const std::string activeUtf8 = WinUtils::pathToUtf8(WinUtils::getAppDataDirectory());
        LOG_WARN("自定义数据目录当前不可用，已临时回退至默认目录: configured={}, active={}",
                 configuredUtf8, activeUtf8);
        if (!WinUtils::isAutomatedTestEnvironment()) {
            const std::string toastMsg = data_dir_rpc_detail::localizedUiText(
                "自定义数据目录当前不可用，已临时回退至默认目录",
                "Custom data directory unavailable; temporarily using default directory");
            (void)MainThreadDispatcher::instance().postDeferred([toastMsg]() {
                ToastOverlay::instance().showToast(toastMsg);
            });
        }
    }
}

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_DATADIRMIGRATIONRPC_H
