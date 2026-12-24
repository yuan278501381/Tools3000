// ─────────────────────────────────────────────────────────────────────────────
// MessageBridgeSystemHandlers.cpp — 自启动管理、系统信息、窗口图标枚举与 Picasa 看图器 IPC 处理器
// ─────────────────────────────────────────────────────────────────────────────

#include "core/ipc/MessageBridgeInternal.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/AutoStartPolicy.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/config/ConfigManager.h"
#include "core/text/ChineseScriptConverter.h"
#include "core/utils/WinUtils.h"
#include "core/utils/ShellIntegrationManager.h"
#include "core/utils/ScreenWindowPicker.h"
#include "core/update/UpdateChecker.h"
#include "core/Tools3000Version.h"

#include <windows.h>
#include <shellapi.h>
#include <tlhelp32.h>
#include <wincodec.h>
#include <wrl/client.h>
#include <algorithm>
#include <atomic>
#include <cctype>
#include <cstring>
#include <cwchar>
#include <filesystem>
#include <iterator>
#include <list>
#include <mutex>
#include <optional>
#include <string>
#include <string_view>
#include <thread>
#include <unordered_map>
#include <unordered_set>
#include <utility>
#include <vector>

#pragma comment(lib, "windowscodecs.lib")

namespace tools3000::core::bridge_detail {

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

void updateAutoStartCache(bool enabled) {
    s_autoStartCached.store(enabled, std::memory_order_relaxed);
    s_autoStartCacheValid.store(true, std::memory_order_release);
}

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

}  // namespace

bool getCachedAutoStart(bool forceRefresh) {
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

bool setAutoStart(bool enabled) {
    const bool ok = setAutoStartImpl(enabled);
    if (ok) {
        updateAutoStartCache(enabled);
    }
    return ok;
}

namespace {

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

}  // namespace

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
        {"contextMenuOpenImage", ShellIntegrationManager::isActionEnabled(ShellContextAction::PicasaViewer)},
    };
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

void registerSystemHandlers(MessageBridge& bridge) {
    // ── 应用系统信息 ─────────────────────────────────────────────────────
    bridge.registerHostHandler("app.getSystemInfo", [](const json&) -> json {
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
    // 有界负缓存（60s TTL / 上限 256 项）：避免未安装/未运行进程在每次重开设置页时重复全量进程快照与跨线程 Win32 探测
    struct BoundedNegativeTickCache {
        enum : size_t { kCapacity = 256u };
        enum : ULONGLONG { kTtlMs = 60000ULL };
        std::mutex mutex;
        std::unordered_map<std::wstring, ULONGLONG> map;

        bool isRecentlyMissed(const std::wstring& key) {
            if (key.empty()) return false;
            const ULONGLONG now = GetTickCount64();
            std::lock_guard lock(mutex);
            auto it = map.find(key);
            if (it == map.end()) return false;
            if (now >= it->second && (now - it->second) < kTtlMs) {
                return true;
            }
            map.erase(it);
            return false;
        }

        void recordMiss(const std::wstring& key) {
            if (key.empty()) return;
            const ULONGLONG now = GetTickCount64();
            std::lock_guard lock(mutex);
            if (map.size() >= kCapacity && map.find(key) == map.end()) {
                map.clear();
            }
            map[key] = now;
        }
    };
    static BoundedNegativeTickCache s_processIconMissCache;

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
    bridge.registerHostHandler("window.getOpenWindows", [extractWindowIconDataUrl](const json&) -> json {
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

    bridge.registerHostHandler("window.startScreenPick", [extractWindowIconDataUrl, resolveExePathFromAppPaths](const json& params) -> json {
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

    bridge.registerHostHandler("window.cancelScreenPick", [](const json& params) -> json {
        std::string reason = "cancelled";
        if (params.is_object() && params.contains("reason") && params["reason"].is_string()) {
            reason = params["reason"].get<std::string>();
        }
        const bool cancelled = ScreenWindowPicker::instance().cancel(reason);
        return {{"success", true}, {"cancelled", cancelled}};
    });

    // ── 通用轻量异步批量进程图标解析 (O(N) 单次进程快照 + App Paths 注册表兜底 + 有界 LRU 缓存) ──
    bridge.registerHostHandler("system.getProcessIcons", [resolveExePathFromAppPaths](const json& params) -> json {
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
            } else if (!s_processIconMissCache.isRecentlyMissed(lowerExe)) {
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
            if (q.iconDataUrl.empty() && !s_processIconMissCache.isRecentlyMissed(q.lowerWithExe)) {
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
                    } else {
                        s_processIconMissCache.recordMiss(q.lowerWithExe);
                    }
                } else {
                    s_processIconMissCache.recordMiss(q.lowerWithExe);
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

    bridge.registerHostHandler("picasaViewer.getStatus", [](const json&) -> json {
        return buildPicasaViewerStatusJson();
    });

    bridge.registerHostHandler("picasaViewer.updateSettings", [](const json& params) -> json {
        if (!params.is_object()) {
            return {{"success", false}, {"error", "invalid settings payload"}};
        }
        const bool hasZoom = params.contains("defaultZoomMode") && params["defaultZoomMode"].is_string();
        const bool hasWinMode = params.contains("defaultWindowMode") && params["defaultWindowMode"].is_string();
        const bool hasCtxMenu = params.contains("contextMenuOpenImage") && params["contextMenuOpenImage"].is_boolean();
        if (!hasZoom && !hasWinMode && !hasCtxMenu) {
            return {{"success", false}, {"error", "defaultZoomMode, defaultWindowMode, or contextMenuOpenImage is required"}};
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
        if (hasCtxMenu) {
            const bool wantCtx = params["contextMenuOpenImage"].get<bool>();
            regOk = ShellIntegrationManager::setActionEnabled(ShellContextAction::PicasaViewer, wantCtx) && regOk;
        }
        const auto status = buildPicasaViewerStatusJson();
        MessageBridge::instance().pushEvent("picasa_viewer:stateChanged", status);
        return {
            {"success", regOk},
            {"error", regOk ? "" : "failed to persist viewer preference"},
            {"status", status}
        };
    });

    bridge.registerHostHandler("picasaViewer.associateAll", [](const json&) -> json {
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

    bridge.registerHostHandler("picasaViewer.unassociateAll", [](const json&) -> json {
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

    bridge.registerHostHandler("picasaViewer.openFormatConfig", [](const json&) -> json {
        std::wstring args = L"--config";
        const std::wstring langArg = buildPicasaViewerLangArg();
        if (!langArg.empty()) {
            args += L" " + langArg;
        }
        std::string error;
        const bool ok = launchPicasaViewerConfigAndWatch(args, error);
        return {{"success", ok}, {"error", error}};
    });

    bridge.registerHostHandler("picasaViewer.openDefaultApps", [](const json&) -> json {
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

    bridge.registerHostHandler("picasaViewer.launchViewer", [](const json&) -> json {
        const std::wstring langArg = buildPicasaViewerLangArg();
        std::string error;
        const bool ok = launchPicasaViewerDetached(langArg, error);
        if (ok) {
            StatsManager::instance().recordFeatureUsage("use_pv");
        }
        return {{"success", ok}, {"error", error}};
    });

    // 离线 OpenCC 中文简繁互转 RPC（内置于 Tools3000Core，不依赖任何可选插件即可 0ms 调用）
    bridge.registerHostHandler("translate.convertChineseScript", [](const json& params) -> json {
        using namespace tools3000::core::text;
        if (!params.is_object()) {
            return {{"success", false}, {"error", "invalid_request"}};
        }
        const std::string input = params.value("text", std::string{});
        const std::string dirStr = params.value("direction", std::string{"auto"});
        std::string profileStr = params.value("profile", std::string{});
        if (profileStr.empty()) {
            profileStr = ConfigManager::instance().get<std::string>("/translate/zhConvertProfile", "standard");
        }
        const auto direction = ChineseScriptConverter::parseDirection(dirStr);
        const auto profile = ChineseScriptConverter::parseProfile(profileStr);
        const auto conv = ChineseScriptConverter::convertUtf8(input, direction, profile);
        return {
            {"success", true},
            {"text", conv.text},
            {"sourceScript", ChineseScriptConverter::scriptKindToString(conv.detectedSource)},
            {"targetScript", ChineseScriptConverter::scriptKindToString(conv.targetScript)},
            {"changedChars", conv.changedChars},
            {"changed", conv.changed},
            {"profile", ChineseScriptConverter::profileToString(profile)},
            {"dictionaryLoaded", conv.usedOpenCcDictionary}
        };
    });
}

}  // namespace tools3000::core::bridge_detail
