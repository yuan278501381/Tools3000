// ─────────────────────────────────────────────────────────────────────────────
// HostCliAndSingleInstance.cpp — 宿主命令行解析、单实例互斥交接与多图选择器实现
// ─────────────────────────────────────────────────────────────────────────────

#include "host/HostCliAndSingleInstance.h"

#include "core/crash/CrashSessionTracker.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/SessionIsolation.h"
#include "core/utils/ShellIntegrationManager.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "host/HostRuntimeState.h"
#include "host/ManagedChildRegistry.h"
#include "ui/ShellActionCliDispatcher.h"

#include <sddl.h>
#include <shellapi.h>

#include <atomic>
#include <cstddef>
#include <fstream>
#include <iterator>
#include <nlohmann/json.hpp>

namespace tools3000::host {

const ParsedCommandLine& ParsedCommandLine::instance() {
    static ParsedCommandLine s_instance = [] {
        ParsedCommandLine res;
        res.args = parseArgsFromCommandLine(GetCommandLineW());
        return res;
    }();
    return s_instance;
}

std::vector<std::wstring> ParsedCommandLine::parseArgsFromCommandLine(const wchar_t* cmdLine) {
    std::vector<std::wstring> res;
    if (!cmdLine || cmdLine[0] == L'\0') {
        return res;
    }
    int argc = 0;
    if (LPWSTR* argv = CommandLineToArgvW(cmdLine, &argc)) {
        res.reserve(static_cast<size_t>(argc));
        for (int i = 0; i < argc; ++i) {
            res.emplace_back(argv[i]);
        }
        LocalFree(argv);
    }
    return res;
}

bool parseWindowPosFromArgs(const std::vector<std::wstring>& args, int& x, int& y, int& w, int& h) {
    for (size_t i = 1; i < args.size(); ++i) {
        if (args[i].rfind(L"--window-pos=", 0) == 0) {
            std::wstring val = args[i].substr(13);
            size_t p1 = val.find(L',');
            size_t p2 = (p1 != std::wstring::npos) ? val.find(L',', p1 + 1) : std::wstring::npos;
            size_t p3 = (p2 != std::wstring::npos) ? val.find(L',', p2 + 1) : std::wstring::npos;
            if (p1 != std::wstring::npos && p2 != std::wstring::npos && p3 != std::wstring::npos) {
                try {
                    x = std::stoi(val.substr(0, p1));
                    y = std::stoi(val.substr(p1 + 1, p2 - p1 - 1));
                    w = std::stoi(val.substr(p2 + 1, p3 - p2 - 1));
                    h = std::stoi(val.substr(p3 + 1));
                    return true;
                } catch (const std::exception& error) {
                    LOG_WARN("忽略无效的 --window-pos 参数: {}", error.what());
                } catch (...) {
                    LOG_WARN("解析 --window-pos 参数时发生未知异常");
                }
            }
            break;
        }
    }
    return false;
}

bool hasCommandLineFlagInArgs(const std::vector<std::wstring>& args, std::wstring_view flag) {
    const std::wstring target(flag);
    for (size_t i = 1; i < args.size(); ++i) {
        if (_wcsicmp(args[i].c_str(), target.c_str()) == 0) {
            return true;
        }
    }
    return false;
}

std::optional<std::filesystem::path> commandLinePathValueInArgs(
    const std::vector<std::wstring>& args, std::wstring_view prefix) {
    for (size_t index = 1; index < args.size(); ++index) {
        std::wstring_view argument(args[index]);
        if (argument.size() >= prefix.size() &&
            _wcsnicmp(argument.data(), prefix.data(), static_cast<int>(prefix.size())) == 0) {
            const auto rawValue = argument.substr(prefix.size());
            if (!rawValue.empty()) return std::filesystem::path(rawValue);
            break;
        }
    }
    return std::nullopt;
}

std::optional<std::wstring> commandLineStringValueInArgs(
    const std::vector<std::wstring>& args, std::wstring_view prefix) {
    for (size_t index = 1; index < args.size(); ++index) {
        std::wstring_view argument(args[index]);
        if (argument.size() >= prefix.size() &&
            _wcsnicmp(argument.data(), prefix.data(), static_cast<int>(prefix.size())) == 0) {
            const auto rawValue = argument.substr(prefix.size());
            if (!rawValue.empty()) return std::wstring(rawValue);
            break;
        }
    }
    return std::nullopt;
}

std::optional<std::wstring> extractCliNamedArgInArgs(
    const std::vector<std::wstring>& args, std::wstring_view flagName) {
    const std::wstring flagOwned(flagName);
    const std::wstring prefix = flagOwned + L"=";
    for (size_t i = 1; i < args.size(); ++i) {
        std::wstring_view arg(args[i]);
        if (arg.size() > prefix.size() &&
            _wcsnicmp(arg.data(), prefix.data(), static_cast<int>(prefix.size())) == 0) {
            return std::wstring(arg.substr(prefix.size()));
        }
        if (_wcsicmp(args[i].c_str(), flagOwned.c_str()) == 0 && i + 1 < args.size()) {
            if (!args[i + 1].empty()) {
                return args[i + 1];
            }
        }
    }
    return std::nullopt;
}

bool parseWindowPos(int& x, int& y, int& w, int& h) {
    return parseWindowPosFromArgs(ParsedCommandLine::instance().args, x, y, w, h);
}

bool hasCommandLineFlag(std::wstring_view flag) {
    return hasCommandLineFlagInArgs(ParsedCommandLine::instance().args, flag);
}

std::optional<std::filesystem::path> commandLinePathValue(std::wstring_view prefix) {
    return commandLinePathValueInArgs(ParsedCommandLine::instance().args, prefix);
}

std::optional<std::wstring> commandLineStringValue(std::wstring_view prefix) {
    return commandLineStringValueInArgs(ParsedCommandLine::instance().args, prefix);
}

std::optional<std::wstring> extractCliNamedArg(std::wstring_view flagName) {
    return extractCliNamedArgInArgs(ParsedCommandLine::instance().args, flagName);
}

std::optional<std::wstring> extractLaunchWorkspaceArg() {
    return extractCliNamedArg(L"--launch-workspace");
}

void releaseSingleInstanceMutex() {
    auto& state = HostRuntimeState::instance();
    if (!state.singleInstanceMutex) return;
    tools3000::core::CrashSessionTracker::markCleanShutdownIfArmed();
    ReleaseMutex(state.singleInstanceMutex);
    CloseHandle(state.singleInstanceMutex);
    state.singleInstanceMutex = nullptr;
}

HANDLE createSingleInstanceMutex() {
    HANDLE token = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) return nullptr;

    DWORD tokenBytes = 0;
    GetTokenInformation(token, TokenUser, nullptr, 0, &tokenBytes);
    if (tokenBytes == 0) {
        const DWORD error = GetLastError();
        CloseHandle(token);
        SetLastError(error);
        return nullptr;
    }

    std::vector<std::byte> tokenBuffer(tokenBytes);
    if (!GetTokenInformation(token, TokenUser, tokenBuffer.data(), tokenBytes,
                             &tokenBytes)) {
        const DWORD error = GetLastError();
        CloseHandle(token);
        SetLastError(error);
        return nullptr;
    }
    CloseHandle(token);

    const auto* tokenUser = reinterpret_cast<const TOKEN_USER*>(tokenBuffer.data());
    LPWSTR sidText = nullptr;
    if (!ConvertSidToStringSidW(tokenUser->User.Sid, &sidText) || !sidText) {
        return nullptr;
    }

    // The explicit user ACE lets a standard-token successor synchronize with
    // a mutex created by the same user's elevated token. SYSTEM and local
    // administrators retain recovery access; unrelated users receive none.
    // An explicit medium integrity label prevents low-integrity processes from
    // acquiring and indefinitely holding the application hand-off barrier.
    const std::wstring sddl =
        L"D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x00100001;;;" +
        std::wstring(sidText) + L")S:(ML;;NW;;;ME)";
    LocalFree(sidText);

    PSECURITY_DESCRIPTOR descriptor = nullptr;
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.c_str(), SDDL_REVISION_1, &descriptor, nullptr)) {
        return nullptr;
    }

    SECURITY_ATTRIBUTES security{sizeof(security), descriptor, FALSE};
    // CreateMutexW requests MUTEX_ALL_ACCESS when the object already exists.
    // Request only the rights required by the wait/release protocol so the
    // restricted same-user ACE is sufficient across integrity levels.
    // 会话级单实例互斥体（Local\）：同一桌面会话内保持严格单实例并支持 UAC 提权交接，
    // 在 Windows Server 多管理员并发登录（Console + 多个 RDP 会话）时允许各会话独立并行运行。
    const std::wstring mutexName = tools3000::core::SessionIsolation::buildSingleInstanceMutexName(
        hasCommandLineFlag(L"--lifecycle-test-instance"), GetCurrentProcessId());
    (void)kSingleInstanceMutexName;
    HANDLE mutex = CreateMutexExW(
        &security, mutexName.c_str(), 0, SYNCHRONIZE | MUTEX_MODIFY_STATE);
    const DWORD error = GetLastError();
    LocalFree(descriptor);
    SetLastError(error);
    return mutex;
}

bool checkSingleInstance() {
    DWORD restartPid = 0;
    const auto& args = ParsedCommandLine::instance().args;
    for (size_t i = 1; i < args.size(); ++i) {
        if (args[i].rfind(L"--restart-pid=", 0) == 0) {
            restartPid = static_cast<DWORD>(_wtoi(args[i].c_str() + 14));
        }
    }

    auto& state = HostRuntimeState::instance();
    state.singleInstanceMutex = createSingleInstanceMutex();
    if (state.singleInstanceMutex) {
        // The mutex, rather than an arbitrary PID timeout, is the authoritative
        // hand-off barrier. The old process keeps ownership until every tray,
        // hook, plugin and UI host resource has been shut down. A successor may
        // wait, but it can never overlap and publish a second tray icon.
        constexpr DWORD RestartHandoffTimeoutMs = 30'000;
        const DWORD waitResult = WaitForSingleObject(
            state.singleInstanceMutex, restartPid > 0 ? RestartHandoffTimeoutMs : 0);
        if (waitResult == WAIT_OBJECT_0 || waitResult == WAIT_ABANDONED) {
            return true;
        }
        CloseHandle(state.singleInstanceMutex);
        state.singleInstanceMutex = nullptr;
        if (restartPid > 0) {
            // Fail closed. Starting anyway would recreate the exact dual-icon,
            // duplicate-hook and hotkey-conflict failure this barrier prevents.
            return false;
        }
    }

    // 统一查找已有运行实例的消息宿主窗口（优先查找 HWND_MESSAGE 下的纯消息窗，再回退顶层窗口）
    auto findExistingHostWindow = []() -> HWND {
        HWND hwnd = FindWindowExW(HWND_MESSAGE, nullptr, kMessageWindowClassName, nullptr);
        if (!hwnd) {
            hwnd = FindWindowW(kMessageWindowClassName, nullptr);
        }
        return hwnd;
    };

    // 若携带 --launch-workspace 参数，通过受控文件信号 + 注册消息通知已有运行实例直接拉起工作区（不唤醒设置窗口）
    if (const auto wsArg = extractLaunchWorkspaceArg(); wsArg.has_value() && !wsArg->empty()) {
        const auto cfgDir = tools3000::core::WinUtils::getConfigDirectory();
        std::error_code ec;
        std::filesystem::create_directories(cfgDir, ec);
        const auto reqPath = cfgDir / L"window_kit_cli_launch.json";
        const nlohmann::json payload = {
            {"workspaceId", tools3000::core::WinUtils::wstringToUtf8(*wsArg)}
        };
        tools3000::core::WinUtils::atomicWriteFileWithFlush(reqPath.wstring(), payload.dump());
        const UINT msgLaunch = RegisterWindowMessageW(kLaunchWorkspaceBroadcastName);
        HWND existing = findExistingHostWindow();
        if (existing && msgLaunch != 0) {
            PostMessageW(existing, msgLaunch, 0, 0);
        } else if (msgLaunch != 0) {
            PostMessageW(HWND_BROADCAST, msgLaunch, 0, 0);
        }
        return false;
    }

    // 若携带 --pin-image "<path>" 或 --ocr-image "<path>" 参数，通过受控文件信号 + 注册消息通知已有实例直接贴图或进 OCR 工作台
    const auto cliPinForward = extractCliNamedArg(L"--pin-image");
    const auto cliOcrForward = extractCliNamedArg(L"--ocr-image");
    if ((cliPinForward.has_value() && !cliPinForward->empty()) ||
        (cliOcrForward.has_value() && !cliOcrForward->empty())) {
        const bool isOcrMode = cliOcrForward.has_value() && !cliOcrForward->empty();
        const std::wstring& targetImgPath = isOcrMode ? *cliOcrForward : *cliPinForward;
        const auto cfgDir = tools3000::core::WinUtils::getConfigDirectory();
        std::error_code ec;
        std::filesystem::create_directories(cfgDir, ec);
        const auto reqPath = cfgDir / L"cli_pin_image.json";
        const nlohmann::json payload = {
            {"path", tools3000::core::WinUtils::wstringToUtf8(targetImgPath)},
            {"openOcrWorkbench", isOcrMode}
        };
        tools3000::core::WinUtils::atomicWriteFileWithFlush(reqPath.wstring(), payload.dump());
        const UINT msgPin = RegisterWindowMessageW(kPinImageBroadcastName);
        HWND existing = findExistingHostWindow();
        if (existing && msgPin != 0) {
            PostMessageW(existing, msgPin, 0, 0);
        } else if (msgPin != 0) {
            PostMessageW(HWND_BROADCAST, msgPin, 0, 0);
        }
        return false;
    }

    // 若携带 --search-folder / --quicklook / --dialog-add-favorite / --picasa-open，通过受控文件信标通知已有实例
    if (const auto cliShellForward = tools3000::ui::extractCliShellActionArg(extractCliNamedArg);
        cliShellForward.has_value()) {
        const std::wstring normTarget =
            tools3000::core::ShellIntegrationManager::normalizeShellTargetPath(cliShellForward->second);
        if (!normTarget.empty()) {
            (void)tools3000::core::ShellIntegrationManager::writeCliActionRequest(
                tools3000::ui::kShellActionCliFileName, cliShellForward->first, normTarget);
            AllowSetForegroundWindow(ASFW_ANY);
            const UINT msgShell = RegisterWindowMessageW(tools3000::ui::kShellActionBroadcastName);
            HWND existing = findExistingHostWindow();
            if (existing && msgShell != 0) {
                PostMessageW(existing, msgShell, 0, 0);
            } else if (msgShell != 0) {
                PostMessageW(HWND_BROADCAST, msgShell, 0, 0);
            }
        }
        return false;
    }

    // 若携带 --open-settings <page> 参数，通知已有实例打开设置并跳转指定页签
    if (const auto pageArg = extractCliNamedArg(L"--open-settings"); pageArg.has_value() && !pageArg->empty()) {
        const auto cfgDir = tools3000::core::WinUtils::getConfigDirectory();
        std::error_code ec;
        std::filesystem::create_directories(cfgDir, ec);
        const auto reqPath = cfgDir / L"cli_open_settings.json";
        const nlohmann::json payload = {
            {"page", tools3000::core::WinUtils::wstringToUtf8(*pageArg)}
        };
        tools3000::core::WinUtils::atomicWriteFileWithFlush(reqPath.wstring(), payload.dump());
        AllowSetForegroundWindow(ASFW_ANY);
        const UINT msgOpen = RegisterWindowMessageW(kOpenSettingsPageBroadcastName);
        HWND existing = findExistingHostWindow();
        if (existing && msgOpen != 0) {
            PostMessageW(existing, msgOpen, 0, 0);
        } else if (msgOpen != 0) {
            PostMessageW(HWND_BROADCAST, msgOpen, 0, 0);
        }
        return false;
    }

    // 若携带 --todo-list <list_id> 参数，通知已有实例直接打开 To Do 并切换到目标清单
    if (const auto todoArg = extractCliNamedArg(L"--todo-list"); todoArg.has_value() && !todoArg->empty()) {
        const auto cfgDir = tools3000::core::WinUtils::getConfigDirectory();
        std::error_code ec;
        std::filesystem::create_directories(cfgDir, ec);
        const auto reqPath = cfgDir / L"cli_open_todo_list.json";
        const nlohmann::json payload = {
            {"view", tools3000::core::WinUtils::wstringToUtf8(*todoArg)}
        };
        tools3000::core::WinUtils::atomicWriteFileWithFlush(reqPath.wstring(), payload.dump());
        AllowSetForegroundWindow(ASFW_ANY);
        const UINT msgTodo = RegisterWindowMessageW(kOpenTodoListBroadcastName);
        HWND existing = findExistingHostWindow();
        if (existing && msgTodo != 0) {
            PostMessageW(existing, msgTodo, 0, 0);
        } else if (msgTodo != 0) {
            PostMessageW(HWND_BROADCAST, msgTodo, 0, 0);
        }
        return false;
    }

    // 允许现有后台实例将窗口置顶于前台
    AllowSetForegroundWindow(ASFW_ANY);

    // 依然被占用时，通知已有实例唤醒并弹出设置窗口
    HWND existing = findExistingHostWindow();
    if (existing) {
        DWORD targetPid = 0;
        GetWindowThreadProcessId(existing, &targetPid);
        if (targetPid > 0) {
            AllowSetForegroundWindow(targetPid);
        }
        PostMessageW(existing, kWmShowSettings, 0, 0);
    } else {
        HWND settingsWnd = findGpuiSettingsWindow();
        if (settingsWnd) {
            DWORD targetPid = 0;
            GetWindowThreadProcessId(settingsWnd, &targetPid);
            if (targetPid > 0) {
                AllowSetForegroundWindow(targetPid);
            }
            ShowWindow(settingsWnd, IsIconic(settingsWnd) ? SW_RESTORE : SW_SHOW);
            SetForegroundWindow(settingsWnd);
        }
        UINT msgShow = RegisterWindowMessageW(L"Tools3000_ShowSettings_Broadcast");
        PostMessageW(HWND_BROADCAST, msgShow, 0, 0);
    }
    return false;
}

MultiImagePickOutcome pickFeedbackImageFilesOutOfProcess(size_t maxCount) {
    MultiImagePickOutcome outcome{};
    const std::wstring title = tools3000::core::trW(
        L"选择图片或短录屏附件",
        L"Select Images or Short Video Clip");
    const std::wstring filterLabel = tools3000::core::trW(
        L"图片与短录屏 (*.png;*.jpg;*.jpeg;*.webp;*.gif;*.mp4;*.webm)",
        L"Images & Short Clips (*.png;*.jpg;*.jpeg;*.webp;*.gif;*.mp4;*.webm)");

    const std::filesystem::path exePath = tools3000::core::WinUtils::getExePath();
    const std::wstring exeNameLower = tools3000::core::WinUtils::toLower(exePath.filename().wstring());
    if (exeNameLower == L"tools3000.exe") {
        static std::atomic<uint64_t> s_multiImgJobSeq{1};
        std::error_code ec;
        const std::filesystem::path tempDir = tools3000::core::WinUtils::getAppDataDirectory() / L"temp";
        std::filesystem::create_directories(tempDir, ec);
        const std::wstring stem = L"t3k_multi_img_" + std::to_wstring(GetCurrentProcessId()) +
                                  L"_" + std::to_wstring(s_multiImgJobSeq.fetch_add(1, std::memory_order_relaxed));
        const std::filesystem::path jobPath = tempDir / (stem + L".job.json");
        const std::filesystem::path resPath = tempDir / (stem + L".res.json");

        struct TempFileCleanup {
            std::filesystem::path p1;
            std::filesystem::path p2;
            ~TempFileCleanup() noexcept {
                std::error_code e;
                std::filesystem::remove(p1, e);
                std::filesystem::remove(p2, e);
            }
        } cleanup{jobPath, resPath};

        const nlohmann::json jobJson = {
            {"title", tools3000::core::WinUtils::wstringToUtf8(title)},
            {"filterLabel", tools3000::core::WinUtils::wstringToUtf8(filterLabel)},
            {"filterPattern", "*.png;*.jpg;*.jpeg;*.webp;*.gif;*.mp4;*.webm"},
            {"maxCount", maxCount},
            {"resultPath", tools3000::core::WinUtils::pathToUtf8(resPath)}
        };
        if (tools3000::core::WinUtils::atomicWriteFileWithFlush(
                jobPath.wstring(),
                jobJson.dump(-1, ' ', false, nlohmann::json::error_handler_t::replace))) {
            std::wstring cmdLine = L"\"" + exePath.wstring() +
                                   L"\" --worker=multi-image-dialog --job=\"" + jobPath.wstring() + L"\"";
            STARTUPINFOW si{};
            si.cb = sizeof(si);
            PROCESS_INFORMATION pi{};
            std::vector<wchar_t> cmdBuf(cmdLine.begin(), cmdLine.end());
            cmdBuf.push_back(L'\0');
            if (CreateProcessW(exePath.c_str(), cmdBuf.data(), nullptr, nullptr, FALSE,
                               0, nullptr, nullptr, &si, &pi)) {
                (void)tools3000::core::WinUtils::assignProcessToCurrentJob(pi.hProcess);
                AllowSetForegroundWindow(pi.dwProcessId);
                constexpr DWORD kDialogTimeoutMs = 10u * 60u * 1000u;
                const DWORD waitRes = WaitForSingleObject(pi.hProcess, kDialogTimeoutMs);
                if (waitRes == WAIT_TIMEOUT) {
                    TerminateProcess(pi.hProcess, ERROR_TIMEOUT);
                }
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);

                std::ifstream rfs(resPath, std::ios::binary);
                if (rfs) {
                    const std::string resRaw((std::istreambuf_iterator<char>(rfs)), std::istreambuf_iterator<char>());
                    const nlohmann::json parsed = nlohmann::json::parse(resRaw, nullptr, false);
                    if (parsed.is_object()) {
                        outcome.accepted = parsed.value("accepted", false);
                        outcome.cancelled = parsed.value("cancelled", false);
                        if (parsed.contains("paths") && parsed["paths"].is_array()) {
                            for (const auto& el : parsed["paths"]) {
                                if (el.is_string() && !el.get_ref<const std::string&>().empty()) {
                                    outcome.paths.push_back(
                                        tools3000::core::WinUtils::utf8ToPath(el.get<std::string>()));
                                }
                            }
                        }
                        return outcome;
                    }
                }
            }
        }
    }

    // 极端兜底：仍严格走 OutOfProcessFileDialog 单选隔离通道，绝不在常驻主进程触发 CLR 污染
    tools3000::core::FileDialogRequest fallbackReq{};
    fallbackReq.mode = tools3000::core::FileDialogMode::OpenFile;
    fallbackReq.title = title;
    fallbackReq.filters = {{filterLabel, L"*.png;*.jpg;*.jpeg;*.webp;*.gif;*.mp4;*.webm"}};
    const auto fallbackRes = tools3000::core::OutOfProcessFileDialog::show(fallbackReq);
    outcome.accepted = fallbackRes.accepted && !fallbackRes.selectedPath.empty();
    outcome.cancelled = fallbackRes.cancelled || !outcome.accepted;
    if (outcome.accepted) {
        outcome.paths.push_back(fallbackRes.selectedPath);
    }
    return outcome;
}

}  // namespace tools3000::host
