#pragma once
#ifndef TOOLS3000_SERVICE_SERVICERUNTIMESUPPORT_H
#define TOOLS3000_SERVICE_SERVICERUNTIMESUPPORT_H

// ─────────────────────────────────────────────────────────────────────────────
// ServiceRuntimeSupport.h — 搜索服务启动基础设施（宽字符编码、安全滚动日志、
// 便携/数据目录寻址与单实例互斥锁），高内聚独立于管道分发主控逻辑。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <shellapi.h>
#include <shlobj.h>

#include <algorithm>
#include <filesystem>
#include <iostream>
#include <limits>
#include <memory>
#include <mutex>
#include <string>
#include <string_view>
#include <vector>

#include <spdlog/spdlog.h>
#include <spdlog/sinks/base_sink.h>
#include <spdlog/sinks/stdout_color_sinks.h>

#include "../common/AtomicFile.h"
#include "PipeClientAuth.h"

namespace tools3000::service::runtime_support {

inline std::string wideToUtf8Bounded(const std::wstring& wstr) {
    if (wstr.empty()) return std::string();
    constexpr size_t kMaxWin32Chars = static_cast<size_t>((std::numeric_limits<int>::max)() / 4);
    const int srcLen = static_cast<int>((std::min)(wstr.size(), kMaxWin32Chars));
    const int size_needed = WideCharToMultiByte(CP_UTF8, 0, wstr.data(), srcLen, nullptr, 0, nullptr, nullptr);
    if (size_needed <= 0) return std::string();
    std::string strTo(static_cast<size_t>(size_needed), '\0');
    const int written = WideCharToMultiByte(CP_UTF8, 0, wstr.data(), srcLen, strTo.data(), size_needed, nullptr, nullptr);
    if (written <= 0) return std::string();
    strTo.resize(static_cast<size_t>(written));
    return strTo;
}

inline std::wstring utf8ToWideBounded(const std::string& str) {
    if (str.empty()) return std::wstring();
    constexpr size_t kMaxWin32Bytes = static_cast<size_t>((std::numeric_limits<int>::max)() / 2);
    const int srcLen = static_cast<int>((std::min)(str.size(), kMaxWin32Bytes));
    const int size_needed = MultiByteToWideChar(CP_UTF8, 0, str.data(), srcLen, nullptr, 0);
    if (size_needed <= 0) return std::wstring();
    std::wstring wstrTo(static_cast<size_t>(size_needed), L'\0');
    const int written = MultiByteToWideChar(CP_UTF8, 0, str.data(), srcLen, wstrTo.data(), size_needed);
    if (written <= 0) return std::wstring();
    wstrTo.resize(static_cast<size_t>(written));
    return wstrTo;
}

inline std::filesystem::path getServiceExeDirectory() {
    std::vector<wchar_t> buffer(MAX_PATH, L'\0');
    while (buffer.size() <= 32768) {
        SetLastError(ERROR_SUCCESS);
        const DWORD copied = GetModuleFileNameW(
            nullptr, buffer.data(), static_cast<DWORD>(buffer.size()));
        if (copied == 0) {
            return {};
        }
        if (copied < buffer.size() - 1 && GetLastError() != ERROR_INSUFFICIENT_BUFFER) {
            return std::filesystem::path(std::wstring(buffer.data(), copied)).parent_path();
        }
        if (buffer.size() >= 32768) {
            return std::filesystem::path(std::wstring(buffer.data(), copied)).parent_path();
        }
        buffer.resize(buffer.size() * 2, L'\0');
    }
    return {};
}

inline std::filesystem::path detectPortableDataDirBesideServiceExe() {
    const std::filesystem::path exeDir = getServiceExeDirectory();
    if (exeDir.empty()) {
        return {};
    }
    std::error_code ec;
    if (std::filesystem::is_directory(exeDir / L".tools3000", ec)) {
        return exeDir / L".tools3000";
    }
    ec.clear();
    if (std::filesystem::is_directory(exeDir / L"data", ec)) {
        return exeDir / L"data";
    }
    ec.clear();
    if (std::filesystem::is_directory(exeDir / L"portable_data", ec)) {
        return exeDir / L"portable_data";
    }
    ec.clear();
    if (std::filesystem::is_regular_file(exeDir / L"portable.flag", ec) &&
        !std::filesystem::exists(exeDir / L"unins000.exe", ec)) {
        return exeDir / L"data";
    }
    return {};
}

inline std::wstring resolveServiceDbPath(const std::wstring& customDbDir) {
    const bool isLocalSystem = tools3000::service::pipe_auth::isCurrentProcessLocalSystem();

    if (isLocalSystem) {
        const std::filesystem::path portableDir = detectPortableDataDirBesideServiceExe();
        if (!portableDir.empty() &&
            !tools3000::common::pathContainsReparsePoint(portableDir.wstring()) &&
            tools3000::common::ensureDirectorySafeNoReparse(portableDir.wstring())) {
            return (portableDir / L"Tools3000.db").wstring();
        }
        return L"";
    }

    auto makeDbPathInDir = [](const std::filesystem::path& dir, bool syncEnvRoot) -> std::wstring {
        if (dir.empty()) return L"";
        std::error_code ec;
        std::filesystem::create_directories(dir, ec);
        if (syncEnvRoot && dir.is_absolute()) {
            const DWORD existingLen = GetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", nullptr, 0);
            if (existingLen <= 1) {
                (void)SetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", dir.c_str());
            }
        }
        return (dir / L"Tools3000.db").wstring();
    };

    if (!customDbDir.empty()) {
        const std::filesystem::path argPath(customDbDir);
        if (argPath.is_absolute()) {
            return makeDbPathInDir(argPath, /*syncEnvRoot=*/true);
        }
        spdlog::warn("Ignoring non-absolute --db-dir argument");
    }

    const DWORD envLen = GetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", nullptr, 0);
    if (envLen > 1) {
        std::vector<wchar_t> envBuf(envLen, L'\0');
        const DWORD copied = GetEnvironmentVariableW(L"TOOLS3000_DATA_ROOT", envBuf.data(), envLen);
        if (copied > 0 && copied < envLen) {
            const std::filesystem::path envPath(std::wstring(envBuf.data(), copied));
            if (envPath.is_absolute()) {
                return makeDbPathInDir(envPath, /*syncEnvRoot=*/false);
            }
        }
    }

    const std::filesystem::path portableDir = detectPortableDataDirBesideServiceExe();
    if (!portableDir.empty()) {
        return makeDbPathInDir(portableDir, /*syncEnvRoot=*/true);
    }

    return L"";
}

// 跨代码页宽字符安全滚动日志 Sink：直接基于 Win32 CreateFileW 写入 UTF-8 日志，
// 彻底免疫无 8.3 短文件名卷与多语种非 ASCII 路径导致的窄串失败。
class WideServiceRotatingFileSink final : public spdlog::sinks::base_sink<std::mutex> {
public:
    WideServiceRotatingFileSink(std::filesystem::path basePath, size_t maxFileSize, size_t maxFiles)
        : m_basePath(std::move(basePath)),
          m_maxFileSize(maxFileSize > 0 ? maxFileSize : 5 * 1024 * 1024),
          m_maxFiles(maxFiles) {
        openLocked();
    }

    ~WideServiceRotatingFileSink() override {
        closeLocked();
    }

protected:
    void sink_it_(const spdlog::details::log_msg& msg) override {
        spdlog::memory_buf_t formatted;
        base_sink<std::mutex>::formatter_->format(msg, formatted);
        if (m_handle == INVALID_HANDLE_VALUE) {
            openLocked();
        }
        if (m_handle == INVALID_HANDLE_VALUE) return;

        if (m_currentSize + formatted.size() > m_maxFileSize) {
            rotateLocked();
        }
        if (m_handle == INVALID_HANDLE_VALUE) return;

        DWORD written = 0;
        if (WriteFile(m_handle, formatted.data(), static_cast<DWORD>(formatted.size()), &written, nullptr)) {
            m_currentSize += written;
        }
    }

    void flush_() override {
        if (m_handle != INVALID_HANDLE_VALUE) {
            FlushFileBuffers(m_handle);
        }
    }

private:
    std::filesystem::path rotatedPath(size_t index) const {
        if (index == 0) return m_basePath;
        std::wstring p = m_basePath.wstring();
        const size_t dot = p.find_last_of(L'.');
        if (dot != std::wstring::npos && dot > m_basePath.parent_path().wstring().size()) {
            return std::filesystem::path(p.substr(0, dot) + L"." + std::to_wstring(index) + p.substr(dot));
        }
        return std::filesystem::path(p + L"." + std::to_wstring(index));
    }

    void openLocked() {
        closeLocked();
        std::error_code ec;
        std::filesystem::create_directories(m_basePath.parent_path(), ec);
        m_handle = CreateFileW(
            m_basePath.wstring().c_str(),
            FILE_APPEND_DATA,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            nullptr,
            OPEN_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            nullptr);
        if (m_handle != INVALID_HANDLE_VALUE) {
            LARGE_INTEGER sz{};
            if (GetFileSizeEx(m_handle, &sz) && sz.QuadPart >= 0) {
                m_currentSize = static_cast<size_t>(sz.QuadPart);
            } else {
                m_currentSize = 0;
            }
        }
    }

    void closeLocked() {
        if (m_handle != INVALID_HANDLE_VALUE) {
            CloseHandle(m_handle);
            m_handle = INVALID_HANDLE_VALUE;
        }
    }

    void rotateLocked() {
        closeLocked();
        std::error_code ec;
        for (size_t i = m_maxFiles; i > 0; --i) {
            const auto src = rotatedPath(i - 1);
            const auto dst = rotatedPath(i);
            if (!std::filesystem::exists(src, ec)) continue;
            if (i == m_maxFiles) {
                std::filesystem::remove(dst, ec);
            }
            MoveFileExW(src.wstring().c_str(), dst.wstring().c_str(), MOVEFILE_REPLACE_EXISTING);
        }
        openLocked();
    }

    std::filesystem::path m_basePath;
    size_t m_maxFileSize;
    size_t m_maxFiles;
    HANDLE m_handle = INVALID_HANDLE_VALUE;
    size_t m_currentSize = 0;
};

inline void initServiceLogger() {
    try {
        auto console_sink = std::make_shared<spdlog::sinks::stdout_color_sink_mt>();
        std::filesystem::path logDir;
        PWSTR programData = nullptr;
        if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_ProgramData, KF_FLAG_CREATE, nullptr,
                                           &programData)) && programData) {
            logDir = std::filesystem::path(programData) / L"Tools3000" / L"logs";
            CoTaskMemFree(programData);
        } else {
            logDir = std::filesystem::temp_directory_path() / L"Tools3000" / L"logs";
        }
        std::filesystem::create_directories(logDir);
        auto file_sink = std::make_shared<WideServiceRotatingFileSink>(
            logDir / L"Tools3000_Service.log", 5 * 1024 * 1024, 3);
        spdlog::sinks_init_list sink_list = { console_sink, file_sink };
        auto logger = std::make_shared<spdlog::logger>("service", sink_list.begin(), sink_list.end());
        spdlog::set_default_logger(logger);
        spdlog::set_level(spdlog::level::info);
        spdlog::flush_on(spdlog::level::info);
    } catch (const spdlog::spdlog_ex& ex) {
        std::cout << "Log init failed: " << ex.what() << std::endl;
    }
}

enum class SingleInstanceLockResult {
    Acquired,
    AlreadyRunning,
    Failed,
};

inline SingleInstanceLockResult acquireServiceSingleInstanceLock() {
    static HANDLE lock = nullptr;

    bool isolatedPortable = false;
    std::wstring isolatedToken;
    int wideArgc = 0;
    LPWSTR* wideArgv = CommandLineToArgvW(GetCommandLineW(), &wideArgc);
    if (wideArgv) {
        for (int i = 1; i < wideArgc; ++i) {
            const std::wstring_view arg = wideArgv[i] ? wideArgv[i] : L"";
            constexpr std::wstring_view tokenPrefix = L"--pipe-token=";
            if (arg == L"--portable-isolated") {
                isolatedPortable = true;
            } else if (arg.starts_with(tokenPrefix)) {
                isolatedToken = std::wstring(arg.substr(tokenPrefix.size()));
            }
        }
        LocalFree(wideArgv);
    }

    if (isolatedPortable && !isolatedToken.empty()) {
        const std::wstring mutexName = L"Local\\Tools3000_Service_Instance_" + isolatedToken;
        lock = CreateMutexW(nullptr, TRUE, mutexName.c_str());
    } else {
        lock = CreateMutexW(nullptr, TRUE, L"Global\\Tools3000_Service_Instance");
        if (!lock && GetLastError() == ERROR_ACCESS_DENIED) {
            lock = CreateMutexW(nullptr, TRUE, L"Local\\Tools3000_Service_Instance");
        }
    }

    if (!lock) {
        spdlog::error("Unable to acquire search-service singleton mutex: {}", GetLastError());
        return SingleInstanceLockResult::Failed;
    }
    if (GetLastError() == ERROR_ALREADY_EXISTS) {
        CloseHandle(lock);
        lock = nullptr;
        return SingleInstanceLockResult::AlreadyRunning;
    }
    return SingleInstanceLockResult::Acquired;
}

}  // namespace tools3000::service::runtime_support

#endif  // TOOLS3000_SERVICE_SERVICERUNTIMESUPPORT_H
