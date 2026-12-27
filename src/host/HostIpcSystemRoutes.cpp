// ─────────────────────────────────────────────────────────────────────────────
// HostIpcSystemRoutes.cpp — 工作流、系统诊断、托盘与生命周期宿主 IPC 路由
// ─────────────────────────────────────────────────────────────────────────────

#include "host/HostIpcRouter.h"

#include "core/commands/ActionPipelineEngine.h"
#include "core/commands/BuiltinCommandBus.h"
#include "core/config/ConfigManager.h"
#include "core/diagnostics/FeedbackHistoryRpc.h"
#include "core/diagnostics/FeedbackMediaRpc.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/remote/RemoteMasterEngine.h"
#include "core/Tools3000Version.h"
#include "core/utils/FileLocksmithEngine.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/RuntimeCapabilities.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "host/HostCliAndSingleInstance.h"
#include "host/HostForegroundAndShortcuts.h"
#include "host/HostRuntimeState.h"
#include "host/ManagedChildRegistry.h"
#include "ui/DataDirMigrationRpc.h"
#include "ui/IClipboardPopupHost.h"
#include "ui/NativeSuperPanelHost.h"
#include "ui/NativeUiHostClient.h"
#include "ui/QuickTranslateZhConvertHelper.h"
#include "ui/ScreenAnnotatorOverlay.h"

#include <zlib.h>

#include <algorithm>
#include <chrono>
#include <cstring>
#include <ctime>
#include <filesystem>
#include <fstream>
#include <optional>
#include <string>
#include <vector>

namespace tools3000::host {

void HostIpcSystemRoutes::registerWorkflowAndCoreSystemRoutes() {
    auto& mb = tools3000::core::MessageBridge::instance();

    mb.registerHostHandler("workflow.getAll", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::core::ActionPipelineEngine::instance().buildCatalogJson();
    });
    mb.registerHostHandler("workflow.save", [](const nlohmann::json& params) -> nlohmann::json {
        auto wf = tools3000::core::ActionPipelineEngine::workflowFromJson(params);
        std::string err;
        const bool ok = tools3000::core::ActionPipelineEngine::instance().saveUserWorkflow(wf, err);
        if (ok) {
            syncWorkflowHotkeys();
            tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", "workflows"}});
        }
        return {{"success", ok}, {"error", err}, {"id", wf.id}};
    });
    mb.registerHostHandler("workflow.delete", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string id = jsonStringOr(params, "id");
        const bool ok = tools3000::core::ActionPipelineEngine::instance().deleteUserWorkflow(id);
        if (ok) {
            syncWorkflowHotkeys();
            tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", "workflows"}});
        }
        return {{"success", ok}};
    });
    mb.registerHostHandler("workflow.setHotkey", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string id = trimAsciiWhitespace(jsonStringOr(params, "id"));
        const std::string rawHotkey = trimAsciiWhitespace(jsonStringOr(params, "hotkey"));
        const bool allowDangerousCommon = jsonBoolOr(params, "allowDangerousCommon", false);
        if (id.empty()) {
            return {{"success", false}, {"error", "workflow_id_empty"}, {"hotkey", ""}};
        }

        auto& hm = tools3000::core::HotkeyManager::instance();
        if (id == tools3000::ui::QuickTranslateZhConvertHelper::kPresetId) {
            return tools3000::ui::QuickTranslateZhConvertHelper::handlePresetHotkeyUpdate(rawHotkey);
        }

        auto validateWorkflowHotkey = [&](const std::string& raw, const std::string& hkName, const std::string& fallbackHk,
                                          std::optional<tools3000::core::HotkeyDef>& outParsed,
                                          tools3000::core::HotkeySafetyLevel& outSafety) -> std::optional<nlohmann::json> {
            outParsed = tools3000::core::HotkeyDef::fromString(raw);
            if (!outParsed || outParsed->isEmpty()) return nlohmann::json{{"success", false}, {"error", "invalid hotkey"}, {"hotkey", fallbackHk}};
            outSafety = tools3000::core::HotkeyManager::classifySafety(*outParsed);
            if (outSafety == tools3000::core::HotkeySafetyLevel::HardBlocked)
                return nlohmann::json{{"success", false}, {"error", "system_reserved_hotkey"}, {"safetyLevel", "hard_blocked"}, {"hotkey", fallbackHk}};
            if (!outParsed->isSafe(/*allowDangerousCommon=*/true)) {
                const std::string reason = tools3000::core::UiI18n::trUtf8(
                    "字母、数字与符号键不可单独绑定，请搭配 Ctrl、Alt、Win 或 Shift 使用",
                    "Letter, digit, and symbol keys cannot be bound alone; combine with Ctrl, Alt, Win, or Shift");
                return nlohmann::json{{"success", false}, {"error", reason}, {"conflictType", "unsafe"}, {"conflictWith", reason}, {"safetyLevel", "hard_blocked"}, {"hotkey", fallbackHk}};
            }
            if (outSafety == tools3000::core::HotkeySafetyLevel::DangerousCommon && !allowDangerousCommon)
                return nlohmann::json{{"success", false}, {"error", "dangerous_common_hotkey"}, {"dangerousCommon", true}, {"safetyLevel", "dangerous_common"}, {"hotkey", fallbackHk}};
            const auto conflict = hm.checkConflict(*outParsed, hkName, allowDangerousCommon);
            if (conflict.hasConflict)
                return nlohmann::json{{"success", false}, {"error", conflict.conflictWith}, {"conflictType", conflict.conflictType}, {"conflictWith", conflict.conflictWith}, {"hotkey", fallbackHk}};
            return std::nullopt;
        };

        if (isTranslateInPlacePresetId(id)) {
            constexpr const char* kTranslateHotkeyName = "Translate In-Place";
            const auto prevDef = hm.getHotkeyDef(kTranslateHotkeyName);
            const std::string prevStr = prevDef ? prevDef->toString() : "";
            const bool prevWasDangerous = prevDef && prevDef->safetyLevel() == tools3000::core::HotkeySafetyLevel::DangerousCommon;
            if (rawHotkey.empty()) {
                if (!hm.clearHotkey(kTranslateHotkeyName)) return {{"success", false}, {"error", "could not disable hotkey"}, {"hotkey", prevStr}};
                if (!tools3000::core::ConfigManager::instance().set("/hotkeys/Translate In-Place", "")) {
                    if (prevDef && !prevDef->isEmpty()) (void)hm.rebindHotkey(kTranslateHotkeyName, *prevDef, prevWasDangerous);
                    return {{"success", false}, {"error", "failed to persist hotkey"}, {"hotkey", prevStr}};
                }
                tools3000::core::HotkeyManager::syncConfirmedDangerousHotkeyConfig(kTranslateHotkeyName, {}, false);
                std::string syncErr;
                (void)tools3000::core::ActionPipelineEngine::instance().setWorkflowHotkey(id, "", syncErr);
                tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {{"name", kTranslateHotkeyName}, {"shortcut", ""}});
                return {{"success", true}, {"error", ""}, {"hotkey", ""}};
            }
            std::optional<tools3000::core::HotkeyDef> parsed;
            tools3000::core::HotkeySafetyLevel safety = tools3000::core::HotkeySafetyLevel::Safe;
            if (auto errResp = validateWorkflowHotkey(rawHotkey, kTranslateHotkeyName, prevStr, parsed, safety)) return *errResp;
            if (!hm.rebindHotkey(kTranslateHotkeyName, *parsed, allowDangerousCommon)) {
                const auto postConflict = hm.checkConflict(*parsed, kTranslateHotkeyName, allowDangerousCommon);
                const std::string errMsg = postConflict.hasConflict && !postConflict.conflictWith.empty() ? postConflict.conflictWith : "hotkey_conflict";
                return {{"success", false}, {"error", errMsg}, {"conflictType", postConflict.conflictType}, {"conflictWith", postConflict.conflictWith}, {"hotkey", prevStr}};
            }
            const std::string normalized = parsed->toString();
            if (!tools3000::core::ConfigManager::instance().set("/hotkeys/Translate In-Place", normalized)) {
                if (prevDef && !prevDef->isEmpty()) (void)hm.rebindHotkey(kTranslateHotkeyName, *prevDef, prevWasDangerous);
                else (void)hm.clearHotkey(kTranslateHotkeyName);
                return {{"success", false}, {"error", "failed to persist hotkey"}, {"hotkey", prevStr}};
            }
            tools3000::core::HotkeyManager::syncConfirmedDangerousHotkeyConfig(
                kTranslateHotkeyName, *parsed, allowDangerousCommon && safety == tools3000::core::HotkeySafetyLevel::DangerousCommon);
            std::string syncErr;
            (void)tools3000::core::ActionPipelineEngine::instance().setWorkflowHotkey(id, normalized, syncErr);
            tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {{"name", kTranslateHotkeyName}, {"shortcut", normalized}});
            return {{"success", true}, {"error", ""}, {"hotkey", normalized}};
        }

        tools3000::core::WorkflowDefinition wf;
        if (!tools3000::core::ActionPipelineEngine::instance().findWorkflowById(id, wf)) {
            return {{"success", false}, {"error", "workflow_not_found"}, {"hotkey", ""}};
        }
        const std::string wfHkName = std::string(kWorkflowHotkeyPrefix) + wf.id;
        std::string normalized;
        std::optional<tools3000::core::HotkeyDef> parsedWf;
        tools3000::core::HotkeySafetyLevel wfSafety = tools3000::core::HotkeySafetyLevel::Safe;
        if (!rawHotkey.empty()) {
            if (auto errResp = validateWorkflowHotkey(rawHotkey, wfHkName, wf.hotkey, parsedWf, wfSafety)) return *errResp;
            normalized = parsedWf->toString();
        }
        std::string err;
        const bool ok = tools3000::core::ActionPipelineEngine::instance().setWorkflowHotkey(wf.id, normalized, err);
        if (ok) {
            if (parsedWf && !normalized.empty()) {
                tools3000::core::HotkeyManager::syncConfirmedDangerousHotkeyConfig(
                    wfHkName, *parsedWf, allowDangerousCommon && wfSafety == tools3000::core::HotkeySafetyLevel::DangerousCommon);
            } else {
                tools3000::core::HotkeyManager::syncConfirmedDangerousHotkeyConfig(wfHkName, {}, false);
            }
            syncWorkflowHotkeys();
            tools3000::core::MessageBridge::instance().pushEvent(
                "hotkeys:changed", {{"name", wfHkName}, {"shortcut", normalized}, {"source", "workflows"}});
        }
        return {{"success", ok}, {"error", err}, {"hotkey", ok ? normalized : wf.hotkey}};
    });
    mb.registerAsyncHostHandler("workflow.dryRun", [](const nlohmann::json& params) -> nlohmann::json {
        return tools3000::core::ActionPipelineEngine::instance().dryRunFromJson(params);
    });
    mb.registerHostHandler("workflow.execute", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string id = jsonStringOr(params, "id");
        tools3000::core::WorkflowDefinition wf;
        if (!tools3000::core::ActionPipelineEngine::instance().findWorkflowById(id, wf)) {
            return {{"success", false}, {"error", "workflow_not_found"}};
        }
        if (!wf.enabled) {
            return {{"success", false}, {"error", "workflow_disabled"}};
        }
        POINT pt{};
        GetCursorPos(&pt);
        auto snap = tools3000::ui::NativeSuperPanelHost::captureContextSnapshot(pt, GetForegroundWindow(), false);
        const bool ok = tools3000::core::ActionPipelineEngine::instance().dispatchWorkflow(id, snap);
        return {{"success", ok}};
    });
    mb.registerHostHandler("superPanel.show", [](const nlohmann::json&) -> nlohmann::json {
        tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
            POINT pt{};
            GetCursorPos(&pt);
            tools3000::ui::NativeSuperPanelHost::instance().toggleAtCursor(pt, GetForegroundWindow());
        });
        return {{"success", true}};
    });
}

void HostIpcSystemRoutes::registerDiagnosticsAndAppRoutes(HWND hwnd) {
    auto& mb = tools3000::core::MessageBridge::instance();

    // 注册打开诊断日志目录 IPC 处理器（统一经 WinUtils::openDirectory 受控目录打开）
    mb.registerHostHandler("app.openLogDir", [](const nlohmann::json&) -> nlohmann::json {
        std::filesystem::path logDir = tools3000::core::WinUtils::getLogDirectory();
        std::error_code ec;
        if (!std::filesystem::exists(logDir, ec)) {
            std::filesystem::create_directories(logDir, ec);
        }
        (void)tools3000::core::WinUtils::openDirectory(logDir.wstring());
        return {{"success", true}, {"path", tools3000::core::WinUtils::wstringToUtf8(logDir.wstring())}};
    });

    // 注册通用目录打开 IPC 处理器（统一承载打开数据目录、备份目录、离线模型目录等入口）
    mb.registerAsyncHostHandler("system.openFolder", [](const nlohmann::json& params) -> nlohmann::json {
        std::string rawPath = jsonStringOr(params, "path");
        std::filesystem::path target;
        if (rawPath.empty()) {
            target = tools3000::core::WinUtils::getAppDataDirectory();
        } else {
            target = std::filesystem::path(tools3000::core::WinUtils::utf8ToWstring(rawPath));
        }
        std::error_code ec;
        if (std::filesystem::is_regular_file(target, ec)) {
            const bool ok = tools3000::core::WinUtils::openFolderAndSelectItem(target.wstring());
            return {{"success", ok}, {"path", tools3000::core::WinUtils::wstringToUtf8(target.wstring())}};
        }
        if (!std::filesystem::exists(target, ec)) {
            std::filesystem::create_directories(target, ec);
        }
        const bool ok = tools3000::core::WinUtils::openDirectory(target.wstring());
        return {{"success", ok}, {"path", tools3000::core::WinUtils::wstringToUtf8(target.wstring())}};
    });

    // 注册立即截屏识字 IPC 处理器（直接复用 ActionTriggerOcrEvent 管线）
    mb.registerHostHandler("capture.startOcr", [](const nlohmann::json&) -> nlohmann::json {
        auto& bus = tools3000::core::EventBus::instance();
        if (bus.subscriberCount<tools3000::core::ActionTriggerOcrEvent>() == 0) {
            return {{"success", false}, {"error", "ocr_module_not_loaded"}};
        }
        bus.publish(tools3000::core::ActionTriggerOcrEvent{});
        return {{"success", true}};
    });

    mb.registerHostHandler("system.openFileLocksmith", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string pathUtf8 = jsonStringOr(params, "path");
        if (pathUtf8.empty()) {
            return {{"success", false}, {"error", "empty_path"}};
        }
        const bool ok = tools3000::core::FileLocksmithEngine::launchUnlockWindowProcess(
            tools3000::core::WinUtils::utf8ToWstring(pathUtf8), false);
        return {{"success", ok}};
    });
    mb.registerHostHandler("system.getRuntimeCapabilities", [](const nlohmann::json&) -> nlohmann::json {
        return tools3000::core::RuntimeCapabilities::instance().snapshot().toJson();
    });
    mb.registerHostHandler("system.getShellMenuConfig", [](const nlohmann::json&) -> nlohmann::json {
        bool shiftOnlyReg = false;
        const bool registered = tools3000::core::FileLocksmithEngine::isExplorerContextMenuRegistered(&shiftOnlyReg);
        auto& cfg = tools3000::core::ConfigManager::instance();
        return {
            {"enabled", registered},
            {"shiftOnly", registered ? shiftOnlyReg : cfg.get<bool>("/general/shellMenuShiftOnly", true)}
        };
    });
    mb.registerHostHandler("system.updateShellMenuConfig", [](const nlohmann::json& params) -> nlohmann::json {
        const bool enabled = params.value("enabled", false);
        const bool shiftOnly = params.value("shiftOnly", true);
        auto& cfg = tools3000::core::ConfigManager::instance();
        cfg.set<bool>("/general/shellMenuLocksmithEnabled", enabled);
        cfg.set<bool>("/general/shellMenuShiftOnly", shiftOnly);
        const std::wstring verbLabel = tools3000::core::trW(
            L"使用 Tools3000 查看文件占用/解锁",
            L"Inspect File Locks with Tools3000");
        const bool ok = tools3000::core::FileLocksmithEngine::syncExplorerContextMenu(
            enabled, shiftOnly, tools3000::core::WinUtils::getExePath().wstring(), verbLabel);
        if (ok) {
            tools3000::core::MessageBridge::instance().pushEvent("fileLocksmith:stateChanged", {
                {"enabled", enabled},
                {"shiftOnly", shiftOnly}
            });
        }
        return {{"success", ok}, {"enabled", enabled}, {"shiftOnly", shiftOnly}};
    });
    mb.registerAsyncHostHandler("system.browseFileLocksmithTarget", [](const nlohmann::json& params) -> nlohmann::json {
        const bool pickFolder = params.value("folder", false);
        const bool isZh = tools3000::core::isUiLanguageChinese();
        tools3000::core::FileDialogRequest req;
        req.mode = pickFolder ? tools3000::core::FileDialogMode::PickFolder
                              : tools3000::core::FileDialogMode::OpenFile;
        req.title = pickFolder
            ? tools3000::core::trWCstrFor(isZh, L"选择要检测占用的文件夹", L"Select Folder to Inspect Locks")
            : tools3000::core::trWCstrFor(isZh, L"选择要检测占用的文件", L"Select File to Inspect Locks");
        const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
        if (!dlgRes.accepted || dlgRes.selectedPath.empty()) {
            return {{"success", false}, {"cancelled", true}};
        }
        return {{"success", true}, {"path", tools3000::core::WinUtils::pathToUtf8(dlgRes.selectedPath)}};
    });

    // 方案 C/4A 双轨应用内问题反馈、多媒体附件（截图 + 短录屏）与 10 维隐私脱敏诊断通道
    tools3000::core::registerFeedbackMediaRpcHandlers(
        [](size_t maxCount) -> tools3000::core::FeedbackMediaPickResult {
            const auto picked = pickFeedbackImageFilesOutOfProcess(maxCount);
            return {picked.accepted, picked.cancelled, picked.paths};
        });
    tools3000::core::registerFeedbackHistoryRpcHandlers();
    tools3000::ui::registerDataDirMigrationRpcHandlers(hwnd, kTimerExitForUpdate);

    // 注册导出诊断日志 IPC 处理器（模态保存框 + 磁盘合并解压必须在异步池执行，严禁阻塞 UI 消息泵）
    mb.markMethodAsync("app.exportLogs");
    mb.registerHostHandler("app.exportLogs", [](const nlohmann::json& params) -> nlohmann::json {
        std::optional<std::filesystem::path> savePath;
        const std::string supplied = jsonStringOr(params, "path");
        if (!supplied.empty()) {
            savePath = tools3000::core::WinUtils::utf8ToWstring(supplied);
        } else {
            auto now = std::chrono::system_clock::now();
            auto in_time_t = std::chrono::system_clock::to_time_t(now);
            std::tm tmBuffer{};
            localtime_s(&tmBuffer, &in_time_t);
            std::wstring verW = tools3000::core::WinUtils::utf8ToWstring(tools3000::version::string());
            wchar_t defaultName[128];
            swprintf_s(defaultName, L"Tools3000_Logs_v%ls_%04d%02d%02d_%02d%02d%02d.log",
                       verW.c_str(),
                       tmBuffer.tm_year + 1900, tmBuffer.tm_mon + 1, tmBuffer.tm_mday,
                       tmBuffer.tm_hour, tmBuffer.tm_min, tmBuffer.tm_sec);

            tools3000::core::FileDialogRequest req;
            req.mode = tools3000::core::FileDialogMode::SaveFile;
            req.title = tools3000::core::trWCstr(L"导出 Tools3000 诊断日志", L"Export Tools3000 Diagnostic Logs");
            req.defaultExtension = L"log";
            req.defaultFileName = defaultName;
            req.filters = {
                {tools3000::core::trWCstr(L"日志文件 (*.log;*.txt)", L"Log Files (*.log;*.txt)"), L"*.log;*.txt"},
                {tools3000::core::trWCstr(L"所有文件 (*.*)", L"All Files (*.*)"), L"*.*"},
            };
            const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
            if (dlgRes.accepted && !dlgRes.selectedPath.empty()) {
                savePath = dlgRes.selectedPath;
            }
        }

        if (!savePath) {
            return {{"success", false}, {"cancelled", true}};
        }

        // 刷写日志缓存
        if (tools3000::core::Logger::instance()) {
            tools3000::core::Logger::instance()->flush();
        }

        std::filesystem::path target = *savePath;
        std::ofstream out(target, std::ios::out | std::ios::binary | std::ios::trunc);
        if (!out.is_open()) {
            return {
                {"success", false},
                {"error", tools3000::core::trUtf8Cstr("无法创建目标导出文件", "Failed to create target export file")}
            };
        }

        // 写入环境诊断头
        out << "=======================================================\n";
        out << " Tools3000 诊断日志导出报告\n";
        out << " 软件版本: " << tools3000::version::string() << "\n";
        out << " 进程 PID: " << GetCurrentProcessId() << "\n";
        out << "=======================================================\n\n";

        // 收集并排序所有当前存在的 .log 与归档 .log.gz 文件（防自吞噬循环 + UTF-8 安全文件名）
        std::filesystem::path logDir = tools3000::core::WinUtils::getLogDirectory();
        std::error_code ec;
        if (std::filesystem::exists(logDir, ec)) {
            struct LogCandidate {
                std::filesystem::path path;
                bool isGzip = false;
            };
            std::vector<LogCandidate> candidates;
            for (const auto& entry : std::filesystem::directory_iterator(logDir, ec)) {
                std::error_code entryEc;
                if (!entry.is_regular_file(entryEc)) {
                    continue;
                }
                const auto& filePath = entry.path();
                std::error_code eqEc;
                if (std::filesystem::equivalent(filePath, target, eqEc) && !eqEc) {
                    continue;
                }
                std::wstring lowerName = filePath.filename().wstring();
                if (!lowerName.empty()) {
                    CharLowerBuffW(lowerName.data(), static_cast<DWORD>(lowerName.size()));
                }
                if (lowerName.ends_with(L".log")) {
                    candidates.push_back({filePath, false});
                } else if (lowerName.ends_with(L".log.gz")) {
                    candidates.push_back({filePath, true});
                }
            }

            std::sort(candidates.begin(), candidates.end(), [](const LogCandidate& a, const LogCandidate& b) {
                return a.path.filename().wstring() < b.path.filename().wstring();
            });

            std::vector<char> chunkBuffer(64 * 1024);
            for (const auto& candidate : candidates) {
                out << ">>> File: "
                    << tools3000::core::WinUtils::wstringToUtf8(candidate.path.filename().wstring())
                    << " <<<\n";
                if (candidate.isGzip) {
                    gzFile gzIn = gzopen_w(candidate.path.c_str(), "rb");
                    if (gzIn) {
                        for (;;) {
                            const int n = gzread(gzIn, chunkBuffer.data(), static_cast<unsigned int>(chunkBuffer.size()));
                            if (n <= 0) {
                                break;
                            }
                            out.write(chunkBuffer.data(), n);
                        }
                        gzclose(gzIn);
                    }
                } else {
                    HANDLE hIn = CreateFileW(
                        candidate.path.c_str(),
                        GENERIC_READ,
                        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                        nullptr,
                        OPEN_EXISTING,
                        FILE_ATTRIBUTE_NORMAL,
                        nullptr);
                    if (hIn != INVALID_HANDLE_VALUE) {
                        DWORD bytesRead = 0;
                        while (ReadFile(hIn, chunkBuffer.data(), static_cast<DWORD>(chunkBuffer.size()), &bytesRead, nullptr) &&
                               bytesRead > 0) {
                            out.write(chunkBuffer.data(), static_cast<std::streamsize>(bytesRead));
                        }
                        CloseHandle(hIn);
                    }
                }
                out << "\n\n";
            }
        }

        // 同步附带系统服务日志尾部（ProgramData\Tools3000\logs\Tools3000_Service.log，最多 512 KiB），
        // 避免排查机械盘索引、USN 追赶与服务内存占用时缺少后台服务第一手诊断上下文。
        {
            wchar_t progDataBuf[MAX_PATH]{};
            const DWORD pdLen = GetEnvironmentVariableW(L"ProgramData", progDataBuf, MAX_PATH);
            std::filesystem::path serviceLogPath = (pdLen > 0 && pdLen < MAX_PATH)
                ? (std::filesystem::path(progDataBuf) / L"Tools3000" / L"logs" / L"Tools3000_Service.log")
                : (std::filesystem::path(L"C:\\ProgramData\\Tools3000\\logs\\Tools3000_Service.log"));
            std::error_code svcEc;
            if (std::filesystem::is_regular_file(serviceLogPath, svcEc) && !svcEc) {
                HANDLE hSvc = CreateFileW(
                    serviceLogPath.c_str(),
                    GENERIC_READ,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    nullptr,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    nullptr);
                if (hSvc != INVALID_HANDLE_VALUE) {
                    LARGE_INTEGER fileSize{};
                    constexpr LONGLONG kMaxServiceLogTailBytes = 512LL * 1024LL;
                    bool truncatedHead = false;
                    if (GetFileSizeEx(hSvc, &fileSize) && fileSize.QuadPart > kMaxServiceLogTailBytes) {
                        LARGE_INTEGER seekPos{};
                        seekPos.QuadPart = fileSize.QuadPart - kMaxServiceLogTailBytes;
                        if (SetFilePointerEx(hSvc, seekPos, nullptr, FILE_BEGIN)) {
                            truncatedHead = true;
                        }
                    }
                    out << ">>> File: Tools3000_Service.log (ProgramData"
                        << (truncatedHead ? ", tail 512 KiB" : "")
                        << ") <<<\n";
                    std::vector<char> svcBuf(64 * 1024);
                    DWORD bytesRead = 0;
                    bool skipPartialFirstLine = truncatedHead;
                    while (ReadFile(hSvc, svcBuf.data(), static_cast<DWORD>(svcBuf.size()), &bytesRead, nullptr) &&
                           bytesRead > 0) {
                        const char* ptr = svcBuf.data();
                        DWORD len = bytesRead;
                        if (skipPartialFirstLine) {
                            const void* nl = std::memchr(ptr, '\n', len);
                            if (nl) {
                                const size_t offset = static_cast<const char*>(nl) - ptr + 1;
                                ptr += offset;
                                len -= static_cast<DWORD>(offset);
                                skipPartialFirstLine = false;
                            } else {
                                continue;
                            }
                        }
                        if (len > 0) {
                            out.write(ptr, static_cast<std::streamsize>(len));
                        }
                    }
                    CloseHandle(hSvc);
                    out << "\n\n";
                }
            }
        }
        out.close();

        // 自动在用户配置的文件管理器中高亮选中导出的日志
        std::wstring targetStr = target.wstring();
        tools3000::core::WinUtils::openFolderAndSelectItem(targetStr);

        return {{"success", true}, {"path", tools3000::core::WinUtils::wstringToUtf8(targetStr)}};
    });

    // 注册应用一键热重启 IPC 处理器
    mb.registerHostHandler("app.restart", [hwnd](const nlohmann::json&) -> nlohmann::json {
        auto& state = HostRuntimeState::instance();
        if (state.restartLaunchStarted.exchange(true, std::memory_order_acq_rel)) {
            return {{"success", true}, {"alreadyRestarting", true}};
        }
        if (!launchSameIntegritySuccessor(true)) {
            const DWORD error = GetLastError();
            state.restartLaunchStarted.store(false, std::memory_order_release);
            return {{"success", false}, {"error", "failed to start successor"}, {"win32Error", error}};
        }
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
        return {{"success", true}};
    });

    mb.registerHostHandler("app.restartElevated", [hwnd](const nlohmann::json&) -> nlohmann::json {
        if (tools3000::core::WinUtils::isCurrentProcessElevated()) {
            return {{"success", true}, {"alreadyElevated", true}};
        }
        auto& state = HostRuntimeState::instance();
        if (state.restartLaunchStarted.exchange(true, std::memory_order_acq_rel)) {
            return {{"success", true}, {"alreadyRestarting", true}};
        }
        if (!launchElevatedSuccessor(true)) {
            const DWORD err = GetLastError();
            state.restartLaunchStarted.store(false, std::memory_order_release);
            return {
                {"success", false},
                {"cancelled", err == ERROR_CANCELLED},
                {"error", err == ERROR_CANCELLED ? "uac cancelled" : "failed to start elevated process"}
            };
        }
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
        return {{"success", true}};
    });

    mb.registerHostHandler("app.restartDemoted", [hwnd](const nlohmann::json&) -> nlohmann::json {
        if (!tools3000::core::WinUtils::isCurrentProcessElevated()) {
            return {{"success", true}, {"alreadyDemoted", true}};
        }
        auto& state = HostRuntimeState::instance();
        if (state.restartLaunchStarted.exchange(true, std::memory_order_acq_rel)) {
            return {{"success", true}, {"alreadyRestarting", true}};
        }
        if (!launchUnelevatedSuccessor(true)) {
            const DWORD error = GetLastError();
            state.restartLaunchStarted.store(false, std::memory_order_release);
            return {{"success", false}, {"error", "failed to start unelevated successor"},
                    {"win32Error", error}};
        }
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
        return {{"success", true}};
    });

    // 注册托盘菜单 IPC 处理函数
    mb.registerHostHandler("tray.action", [hwnd](const nlohmann::json& params) -> nlohmann::json {
        const std::string action = jsonStringOr(params, "action");

        // 执行前先隐藏 GPUI 托盘菜单
        if (auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance(); gpui.isConnected()) {
            (void)gpui.sendCommand("tray", "hide", nlohmann::json::object());
        }

        if (action == "openSettings") {
            const std::string page = jsonStringOr(params, "page");
            showSettingsWindow(page);
        } else if (action == "openAbout") {
            showSettingsWindow("about");
        } else if (action == "search") {
            showSearchWindowForActiveEngine("", true);
        } else if (action == "todo") {
            if (!tools3000::core::ConfigManager::instance().get<bool>("/plugins/todo/enabled", true)) {
                return {{"success", false}, {"error", "todo_module_disabled"}};
            }
            if (tools3000::ui::NativeUiHostClient::isGpuiHostAvailable()) {
                auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
                if (gpui.ensureConnected(4000)) {
                    gpui.grantForegroundToHost();
                    (void)gpui.sendCommand("todo", "show", nlohmann::json::object());
                    return {{"success", true}};
                }
            }
            tools3000::core::BuiltinCommandBus::instance().execute(tools3000::core::BuiltinCommand::OpenTodo);
        } else if (action == "clipboard") {
            tools3000::ui::activeClipboardPopupHost().show(GetModuleHandleW(nullptr));
        } else if (action == "screenshot") {
            tools3000::core::EventBus::instance().publish(tools3000::core::ActionTriggerScreenshotEvent{});
        } else if (action == "recording") {
            tools3000::core::EventBus::instance().publish(tools3000::core::ActionToggleRecordingEvent{});
        } else if (action == "screenAnnotator") {
            tools3000::ui::ScreenAnnotatorOverlay::instance().toggle();
        } else if (action == "pauseGesture") {
            tools3000::core::EventBus::instance().publish(tools3000::core::ActionToggleGesturePauseEvent{});
        } else if (action == "emergencyFlush") {
            tools3000::core::RemoteMasterEngine::instance().flushModifiers(nullptr, true);
            return {{"success", true}};
        } else if (action == "restartElevated") {
            tools3000::core::ConfigManager::instance().set<bool>("/general/runAsAdmin", true);
            auto& state = HostRuntimeState::instance();
            if (state.restartLaunchStarted.exchange(true, std::memory_order_acq_rel)) {
                return {{"success", true}, {"alreadyRestarting", true}};
            }
            if (launchElevatedSuccessor(true)) {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            } else {
                const DWORD error = GetLastError();
                state.restartLaunchStarted.store(false, std::memory_order_release);
                return {{"success", false}, {"error", "failed to start elevated successor"},
                        {"win32Error", error}};
            }
        } else if (action == "restartDemoted") {
            tools3000::core::ConfigManager::instance().set<bool>("/general/runAsAdmin", false);
            auto& state = HostRuntimeState::instance();
            if (state.restartLaunchStarted.exchange(true, std::memory_order_acq_rel)) {
                return {{"success", true}, {"alreadyRestarting", true}};
            }
            if (!launchUnelevatedSuccessor(true)) {
                const DWORD error = GetLastError();
                state.restartLaunchStarted.store(false, std::memory_order_release);
                return {{"success", false}, {"error", "failed to start unelevated successor"},
                        {"win32Error", error}};
            }
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        } else if (action == "exit") {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        } else {
            return {{"success", false}, {"error", "unknown tray action"}};
        }
        return {{"success", true}};
    });
}

void HostIpcSystemRoutes::registerPostPluginRoutes() {
    // 独立翻译窗口打开命令归属主程序常驻（不依赖 capture 截图插件是否启用/卸载）
    tools3000::core::MessageBridge::instance().registerHostHandler(
        "translate.openWindow", [](const nlohmann::json& params) -> nlohmann::json {
            const std::string text = params.is_object() ? params.value("text", std::string{}) : std::string{};
            const bool autoTr = params.is_object() ? params.value("autoTranslate", !text.empty()) : false;
            tools3000::core::EventBus::instance().publish(
                tools3000::core::ActionOpenTranslatorEvent{text, autoTr});
            return {{"success", true}};
        });
}

}  // namespace tools3000::host
