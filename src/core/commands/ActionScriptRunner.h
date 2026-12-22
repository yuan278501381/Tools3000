#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ActionScriptRunner.h — 动作流外部脚本安全管道执行器与本机解释器自动发现
//
// 核心架构:
//   1. 0 体积按需复用用户本机解释器 (pwsh / powershell / node / python / ahk / custom)，
//      绝不硬打包任何第三方运行时。
//   2. 100% 静默执行 (CREATE_NO_WINDOW + SW_HIDE)，独立匿名管道并发读写 UTF-8
//      stdin / stdout / stderr（父进程端剥离继承句柄，2MB 上限防 OOM 防死锁）。
//   3. Job Object (JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE) + TerminateProcess 进程树超时强杀，
//      同时提供 TOOLS3000_INPUT_FILE / TOOLS3000_OUTPUT_FILE 临时文件双向回退
//      （兼容 AutoHotkey 等 GUI 宿主脚本），退出后 RAII 零残留清理。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_COMMANDS_ACTIONSCRIPTRUNNER_H
#define TOOLS3000_CORE_COMMANDS_ACTIONSCRIPTRUNNER_H

#include "core/utils/WinUtils.h"

#include <windows.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <cctype>
#include <chrono>
#include <cstdint>
#include <cwctype>
#include <filesystem>
#include <fstream>
#include <map>
#include <mutex>
#include <sstream>
#include <string>
#include <string_view>
#include <thread>
#include <unordered_map>
#include <vector>

#include <nlohmann/json.hpp>

namespace tools3000::core {

inline constexpr int kExternalScriptMinTimeoutMs = 500;
inline constexpr int kExternalScriptDefaultTimeoutMs = 5000;
inline constexpr int kExternalScriptMaxTimeoutMs = 30000;
inline constexpr size_t kExternalScriptMaxPipeBytes = 2u * 1024u * 1024u;  // 2MB 输出上限防 OOM

/// 外部脚本步骤执行规范（随 WorkflowDefinition 持久化至 /workflows/items）
struct ExternalScriptSpec {
    /// 解释器类型: "auto" | "pwsh" | "powershell" | "node" | "python" | "ahk" | "custom"
    std::string interpreter = "auto";
    /// 自定义解释器可执行文件路径（留空则按 interpreter 自动探测）
    std::string interpreterPath;
    /// 外部脚本文件路径（可选）
    std::string scriptPath;
    /// 内联脚本代码（可选，运行时写入唯一临时文件执行并在退出后自动删除）
    std::string scriptCode;
    /// 附加命令行参数（可选）
    std::string args;
    /// 执行超时毫秒数（强制钳位在 [500, 30000]）
    int timeoutMs = kExternalScriptDefaultTimeoutMs;
    /// 顶层兼容别名：自定义解释器本地绝对路径（非空时优先于系统 PATH）
    std::string externalInterpreterPath;
};

/// 本机已安装解释器探测结果
struct DetectedInterpreter {
    std::string id;
    std::string label;
    std::string path;
    bool available = false;
};

/// 外部脚本管道执行结构化结果
struct ExternalScriptRunResult {
    bool success = false;
    std::string stdoutUtf8;
    std::string stderrUtf8;
    std::string error;
    std::string interpreterUsed;
    uint32_t exitCode = 0;
    int64_t elapsedMs = 0;
    bool timedOut = false;
};

namespace detail {

inline std::string scriptRunnerTrimAscii(std::string_view sv) {
    size_t start = 0;
    while (start < sv.size() && std::isspace(static_cast<unsigned char>(sv[start]))) {
        ++start;
    }
    size_t end = sv.size();
    while (end > start && std::isspace(static_cast<unsigned char>(sv[end - 1]))) {
        --end;
    }
    return std::string(sv.substr(start, end - start));
}

inline std::string scriptRunnerToLowerAscii(std::string_view sv) {
    std::string out;
    out.reserve(sv.size());
    for (unsigned char ch : sv) {
        out.push_back(static_cast<char>(std::tolower(ch)));
    }
    return out;
}

inline std::wstring scriptRunnerToLowerW(std::wstring_view sv) {
    std::wstring out;
    out.reserve(sv.size());
    for (wchar_t ch : sv) {
        out.push_back(static_cast<wchar_t>(std::towlower(ch)));
    }
    return out;
}

inline std::wstring scriptRunnerExpandEnvW(const std::wstring& raw) {
    if (raw.empty()) return {};
    const DWORD needed = ExpandEnvironmentStringsW(raw.c_str(), nullptr, 0);
    if (needed == 0 || needed > 32768) {
        return raw;
    }
    std::wstring buf(needed, L'\0');
    const DWORD written = ExpandEnvironmentStringsW(raw.c_str(), buf.data(), needed);
    if (written == 0 || written > needed) {
        return raw;
    }
    if (!buf.empty() && buf.back() == L'\0') {
        buf.pop_back();
    }
    return buf;
}

inline std::wstring scriptRunnerUnquoteW(std::wstring s) {
    while (!s.empty() && std::iswspace(s.front())) s.erase(s.begin());
    while (!s.empty() && std::iswspace(s.back())) s.pop_back();
    if (s.size() >= 2 && s.front() == L'"' && s.back() == L'"') {
        s = s.substr(1, s.size() - 2);
    }
    return s;
}

inline bool isRegularFileW(const std::wstring& path) {
    if (path.empty()) return false;
    const DWORD attrs = GetFileAttributesW(path.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0;
}

/// 识别 WindowsApps 下的 Microsoft Store 0 字节应用执行别名 stub（防止调用 python.exe 弹出应用商店）
inline bool isWindowsAppsAliasStub(const std::wstring& path) {
    const std::wstring lower = scriptRunnerToLowerW(path);
    if (lower.find(L"\\microsoft\\windowsapps\\") == std::wstring::npos) {
        return false;
    }
    WIN32_FILE_ATTRIBUTE_DATA data{};
    if (!GetFileAttributesExW(path.c_str(), GetFileExInfoStandard, &data)) {
        return true;
    }
    const bool isReparse = (data.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
    const bool isZeroBytes = (data.nFileSizeHigh == 0 && data.nFileSizeLow == 0);
    return isReparse && isZeroBytes;
}

inline std::wstring searchExeOnPathW(const wchar_t* exeName, bool skipWindowsAppsStub = false) {
    if (!exeName || !*exeName) return {};
    const DWORD needed = SearchPathW(nullptr, exeName, nullptr, 0, nullptr, nullptr);
    if (needed == 0 || needed > 32768) {
        return {};
    }
    std::wstring buf(needed, L'\0');
    wchar_t* filePart = nullptr;
    const DWORD len = SearchPathW(nullptr, exeName, nullptr, needed, buf.data(), &filePart);
    if (len == 0 || len >= needed) {
        return {};
    }
    buf.resize(len);
    if (skipWindowsAppsStub && isWindowsAppsAliasStub(buf)) {
        return {};
    }
    return buf;
}

inline std::wstring findFirstExistingCandidateW(const std::vector<std::wstring>& candidates,
                                                bool skipWindowsAppsStub = false) {
    for (const auto& raw : candidates) {
        const std::wstring expanded = scriptRunnerExpandEnvW(raw);
        if (isRegularFileW(expanded)) {
            if (skipWindowsAppsStub && isWindowsAppsAliasStub(expanded)) {
                continue;
            }
            return expanded;
        }
    }
    return {};
}

inline std::wstring findPythonInStandardDirsW() {
    std::vector<std::wstring> baseDirs = {
        scriptRunnerExpandEnvW(L"%LocalAppData%\\Programs\\Python"),
        L"C:\\Python313",
        L"C:\\Python312",
        L"C:\\Python311",
        L"C:\\Python310",
    };
    std::vector<std::wstring> found;
    for (const auto& dir : baseDirs) {
        std::error_code ec;
        if (!std::filesystem::exists(dir, ec)) continue;
        const std::filesystem::path direct = std::filesystem::path(dir) / L"python.exe";
        if (std::filesystem::is_regular_file(direct, ec)) {
            found.push_back(direct.wstring());
            continue;
        }
        if (std::filesystem::is_directory(dir, ec)) {
            for (const auto& entry : std::filesystem::directory_iterator(dir, ec)) {
                if (!entry.is_directory(ec)) continue;
                const auto py = entry.path() / L"python.exe";
                if (std::filesystem::is_regular_file(py, ec)) {
                    found.push_back(py.wstring());
                }
            }
        }
    }
    if (found.empty()) return {};
    std::sort(found.begin(), found.end(), std::greater<std::wstring>());
    return found.front();
}

struct ScopedWinHandle {
    HANDLE handle = nullptr;
    ScopedWinHandle() = default;
    explicit ScopedWinHandle(HANDLE h) noexcept : handle(h) {}
    ~ScopedWinHandle() noexcept { reset(); }
    ScopedWinHandle(const ScopedWinHandle&) = delete;
    ScopedWinHandle& operator=(const ScopedWinHandle&) = delete;
    ScopedWinHandle(ScopedWinHandle&& other) noexcept : handle(other.handle) { other.handle = nullptr; }
    ScopedWinHandle& operator=(ScopedWinHandle&& other) noexcept {
        if (this != &other) {
            reset();
            handle = other.handle;
            other.handle = nullptr;
        }
        return *this;
    }
    bool valid() const noexcept { return handle != nullptr && handle != INVALID_HANDLE_VALUE; }
    void reset(HANDLE next = nullptr) noexcept {
        if (valid()) {
            CloseHandle(handle);
        }
        handle = next;
    }
    HANDLE release() noexcept {
        HANDLE h = handle;
        handle = nullptr;
        return h;
    }
};

struct ScopedTempFileCleanup {
    std::filesystem::path path;
    ~ScopedTempFileCleanup() noexcept {
        if (!path.empty()) {
            std::error_code ec;
            std::filesystem::remove(path, ec);
        }
    }
};

inline std::filesystem::path makeUniqueScriptTempPath(std::wstring_view prefix, std::wstring_view ext) {
    static std::atomic<uint64_t> s_tempSeq{1};
    const uint64_t seq = s_tempSeq.fetch_add(1, std::memory_order_relaxed);
    const DWORD pid = GetCurrentProcessId();
    const ULONGLONG tick = GetTickCount64();
    std::wstring name = std::wstring(prefix) + L"_" + std::to_wstring(pid) +
                        L"_" + std::to_wstring(tick) + L"_" + std::to_wstring(seq) +
                        std::wstring(ext);
    return std::filesystem::temp_directory_path() / name;
}

inline std::wstring escapePowerShellSingleQuoted(const std::wstring& s) {
    std::wstring out;
    out.reserve(s.size() + 8);
    for (wchar_t ch : s) {
        if (ch == L'\'') {
            out += L"''";
        } else {
            out.push_back(ch);
        }
    }
    return out;
}

/// 构造继承当前进程环境并合并只读注入变量的宽字符环境块 (CREATE_UNICODE_ENVIRONMENT)
inline std::vector<wchar_t> buildMergedEnvironmentBlock(
    const std::unordered_map<std::string, std::string>& extraEnvUtf8) {
    struct CaseInsensitiveLessW {
        bool operator()(const std::wstring& a, const std::wstring& b) const noexcept {
            const size_t minLen = (std::min)(a.size(), b.size());
            for (size_t i = 0; i < minLen; ++i) {
                const wchar_t ca = static_cast<wchar_t>(std::towlower(a[i]));
                const wchar_t cb = static_cast<wchar_t>(std::towlower(b[i]));
                if (ca != cb) return ca < cb;
            }
            return a.size() < b.size();
        }
    };

    std::map<std::wstring, std::pair<std::wstring, std::wstring>, CaseInsensitiveLessW> merged;
    if (LPWCH rawBlock = GetEnvironmentStringsW()) {
        const wchar_t* p = rawBlock;
        while (*p != L'\0') {
            const std::wstring entry(p);
            p += entry.size() + 1;
            const size_t eq = entry.find(L'=');
            if (eq != std::wstring::npos && eq > 0) {
                std::wstring key = entry.substr(0, eq);
                std::wstring val = entry.substr(eq + 1);
                std::wstring mapKey = key;
                merged.insert_or_assign(std::move(mapKey), std::make_pair(std::move(key), std::move(val)));
            }
        }
        FreeEnvironmentStringsW(rawBlock);
    }

    for (const auto& [kUtf8, vUtf8] : extraEnvUtf8) {
        if (kUtf8.empty()) continue;
        std::wstring kW = WinUtils::utf8ToWstring(kUtf8);
        std::wstring vW = WinUtils::utf8ToWstring(vUtf8);
        std::wstring mapKey = kW;
        merged.insert_or_assign(std::move(mapKey), std::make_pair(std::move(kW), std::move(vW)));
    }

    std::vector<wchar_t> block;
    block.reserve(4096);
    for (const auto& [_, kv] : merged) {
        block.insert(block.end(), kv.first.begin(), kv.first.end());
        block.push_back(L'=');
        block.insert(block.end(), kv.second.begin(), kv.second.end());
        block.push_back(L'\0');
    }
    if (block.empty()) {
        block.push_back(L'\0');
    }
    block.push_back(L'\0');
    return block;
}

inline void readPipeToBuffer(HANDLE hPipe, std::string& outBuf, size_t maxBytes) noexcept {
    if (!hPipe || hPipe == INVALID_HANDLE_VALUE) return;
    std::array<char, 4096> chunk{};
    DWORD bytesRead = 0;
    while (ReadFile(hPipe, chunk.data(), static_cast<DWORD>(chunk.size()), &bytesRead, nullptr) &&
           bytesRead > 0) {
        if (outBuf.size() < maxBytes) {
            const size_t remain = maxBytes - outBuf.size();
            const size_t toCopy = (std::min)(remain, static_cast<size_t>(bytesRead));
            outBuf.append(chunk.data(), toCopy);
        }
    }
}

inline std::string stripSingleTrailingNewline(std::string s) {
    if (!s.empty() && s.back() == '\n') {
        s.pop_back();
        if (!s.empty() && s.back() == '\r') {
            s.pop_back();
        }
    }
    return s;
}

inline std::wstring tempExtensionForInterpreter(std::string_view interpId) {
    if (interpId == "pwsh" || interpId == "powershell") return L".ps1";
    if (interpId == "node") return L".js";
    if (interpId == "python") return L".py";
    if (interpId == "ahk") return L".ahk";
    return L".txt";
}

}  // namespace detail

/// 规范化外部脚本解释器标识
inline std::string normalizeExternalInterpreter(std::string_view raw) {
    const std::string lower = detail::scriptRunnerToLowerAscii(detail::scriptRunnerTrimAscii(raw));
    if (lower == "pwsh" || lower == "powershell" || lower == "node" ||
        lower == "python" || lower == "ahk" || lower == "custom") {
        return lower;
    }
    return "auto";
}

/// 钳位外部脚本超时毫秒数至安全区间 [500, 30000]
inline int clampExternalScriptTimeoutMs(int timeoutMs) noexcept {
    if (timeoutMs < kExternalScriptMinTimeoutMs) return kExternalScriptMinTimeoutMs;
    if (timeoutMs > kExternalScriptMaxTimeoutMs) return kExternalScriptMaxTimeoutMs;
    return timeoutMs;
}

/// 提取外部脚本规范中的有效自定义解释器路径（优先 externalInterpreterPath，回退 interpreterPath）
inline std::string effectiveExternalInterpreterPath(const ExternalScriptSpec& spec) {
    const std::string ext = detail::scriptRunnerTrimAscii(spec.externalInterpreterPath);
    if (!ext.empty()) return ext;
    return detail::scriptRunnerTrimAscii(spec.interpreterPath);
}

/// 校验解释器路径中是否包含命令注入元字符或控制字符
inline bool hasUnsafeInterpreterPathChars(std::wstring_view rawPath) noexcept {
    if (rawPath.empty()) return true;
    size_t start = 0;
    size_t end = rawPath.size();
    while (start < end && std::iswspace(rawPath[start])) ++start;
    while (end > start && std::iswspace(rawPath[end - 1])) --end;
    if (start >= end) return true;
    if (end - start >= 2 && rawPath[start] == L'"' && rawPath[end - 1] == L'"') {
        ++start;
        --end;
    }
    if (start >= end) return true;
    for (size_t i = start; i < end; ++i) {
        const wchar_t ch = rawPath[i];
        if (ch < 0x20 || ch == 0x7F) return true;
        if (ch == L'&' || ch == L'|' || ch == L';' || ch == L'<' || ch == L'>' ||
            ch == L'^' || ch == L'`' || ch == L'$' || ch == L'"' || ch == L'\'' ||
            ch == L'*' || ch == L'?' || ch == L'!') {
            return true;
        }
    }
    return false;
}

/// 校验路径格式是否属于安全本地可执行路径（无命令注入元字符、非 UNC、无 .. 穿越、扩展名为 .exe/.com）
inline bool isSafeExecutablePathSyntaxW(const std::wstring& expandedUnquoted) {
    if (expandedUnquoted.size() < 6) return false;
    if (hasUnsafeInterpreterPathChars(expandedUnquoted)) return false;
    // 禁止 UNC 网络路径
    if ((expandedUnquoted[0] == L'\\' && expandedUnquoted[1] == L'\\') ||
        (expandedUnquoted[0] == L'/' && expandedUnquoted[1] == L'/')) {
        return false;
    }
    // 要求本地绝对盘符路径（如 C:\... 或 D:/...）
    const bool hasDrive =
        ((expandedUnquoted[0] >= L'A' && expandedUnquoted[0] <= L'Z') ||
         (expandedUnquoted[0] >= L'a' && expandedUnquoted[0] <= L'z')) &&
        expandedUnquoted[1] == L':' &&
        (expandedUnquoted[2] == L'\\' || expandedUnquoted[2] == L'/');
    if (!hasDrive) return false;
    // 禁止路径穿越段 ".."
    std::error_code ec;
    const std::filesystem::path p(expandedUnquoted);
    for (const auto& part : p) {
        if (part == L"..") return false;
    }
    const std::wstring ext = detail::scriptRunnerToLowerW(p.extension().wstring());
    if (ext != L".exe" && ext != L".com") return false;
    return true;
}

/// 完整安全校验：检查路径安全格式且对应本地常规可执行文件真实存在
inline bool isSafeLocalExecutablePath(std::string_view utf8Path) {
    const std::string trimmed = detail::scriptRunnerTrimAscii(utf8Path);
    if (trimmed.empty()) return false;
    const std::wstring rawW = WinUtils::utf8ToWstring(trimmed);
    if (hasUnsafeInterpreterPathChars(rawW)) return false;
    const std::wstring expanded = detail::scriptRunnerUnquoteW(detail::scriptRunnerExpandEnvW(rawW));
    if (!isSafeExecutablePathSyntaxW(expanded)) return false;
    return detail::isRegularFileW(expanded) && !detail::isWindowsAppsAliasStub(expanded);
}

inline std::string inferInterpreterIdFromExePath(const std::wstring& exePathW) {
    const std::wstring fname = detail::scriptRunnerToLowerW(std::filesystem::path(exePathW).filename().wstring());
    if (fname == L"pwsh.exe") return "pwsh";
    if (fname == L"powershell.exe") return "powershell";
    if (fname == L"node.exe") return "node";
    if (fname == L"python.exe" || fname == L"python3.exe" || fname == L"py.exe" ||
        fname.rfind(L"python3", 0) == 0) {
        return "python";
    }
    if (fname.rfind(L"autohotkey", 0) == 0) return "ahk";
    return "custom";
}

/// JSON -> ExternalScriptSpec（100% 向后兼容缺失字段，双兼容 interpreterPath / externalInterpreterPath）
inline ExternalScriptSpec externalScriptSpecFromJson(const nlohmann::json& obj) {
    ExternalScriptSpec spec;
    if (!obj.is_object()) return spec;
    spec.interpreter = normalizeExternalInterpreter(obj.value("interpreter", std::string{"auto"}));
    spec.interpreterPath = detail::scriptRunnerTrimAscii(obj.value("interpreterPath", std::string{}));
    spec.externalInterpreterPath = detail::scriptRunnerTrimAscii(obj.value("externalInterpreterPath", std::string{}));
    if (spec.externalInterpreterPath.empty() && !spec.interpreterPath.empty()) {
        spec.externalInterpreterPath = spec.interpreterPath;
    } else if (spec.interpreterPath.empty() && !spec.externalInterpreterPath.empty()) {
        spec.interpreterPath = spec.externalInterpreterPath;
    }
    spec.scriptPath = detail::scriptRunnerTrimAscii(obj.value("scriptPath", std::string{}));
    spec.scriptCode = obj.value("scriptCode", std::string{});
    spec.args = obj.value("args", std::string{});
    spec.timeoutMs = clampExternalScriptTimeoutMs(obj.value("timeoutMs", kExternalScriptDefaultTimeoutMs));
    return spec;
}

/// ExternalScriptSpec -> JSON
inline nlohmann::json externalScriptSpecToJson(const ExternalScriptSpec& spec) {
    const std::string effPath = effectiveExternalInterpreterPath(spec);
    return nlohmann::json{
        {"interpreter", normalizeExternalInterpreter(spec.interpreter)},
        {"interpreterPath", effPath},
        {"externalInterpreterPath", effPath},
        {"scriptPath", spec.scriptPath},
        {"scriptCode", spec.scriptCode},
        {"args", spec.args},
        {"timeoutMs", clampExternalScriptTimeoutMs(spec.timeoutMs)},
    };
}

/// 探测用户本机已安装的脚本解释器 (pwsh / powershell / node / python / ahk)
inline std::vector<DetectedInterpreter> detectInstalledInterpreters() {
    std::vector<DetectedInterpreter> out;
    out.reserve(5);

    auto probe = [&](const char* id, const char* label, const std::wstring& foundPath) {
        DetectedInterpreter item;
        item.id = id;
        item.label = label;
        if (!foundPath.empty()) {
            item.path = WinUtils::wstringToUtf8(foundPath);
            item.available = true;
        }
        out.push_back(std::move(item));
    };

    // 1. PowerShell 7 (pwsh)
    std::wstring pwshPath = detail::searchExeOnPathW(L"pwsh.exe");
    if (pwshPath.empty()) {
        pwshPath = detail::findFirstExistingCandidateW({
            L"%ProgramFiles%\\PowerShell\\7\\pwsh.exe",
            L"%ProgramFiles%\\PowerShell\\7-preview\\pwsh.exe",
            L"%LocalAppData%\\Microsoft\\PowerShell\\7\\pwsh.exe",
        });
    }
    probe("pwsh", "PowerShell 7", pwshPath);

    // 2. Windows PowerShell 5.1
    std::wstring psPath = detail::searchExeOnPathW(L"powershell.exe");
    if (psPath.empty()) {
        psPath = detail::findFirstExistingCandidateW({
            L"%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe",
        });
    }
    probe("powershell", "Windows PowerShell", psPath);

    // 3. Node.js
    std::wstring nodePath = detail::searchExeOnPathW(L"node.exe");
    if (nodePath.empty()) {
        nodePath = detail::findFirstExistingCandidateW({
            L"%ProgramFiles%\\nodejs\\node.exe",
            L"%LocalAppData%\\Programs\\nodejs\\node.exe",
        });
    }
    probe("node", "Node.js", nodePath);

    // 4. Python（过滤 WindowsApps 0 字节应用商店别名 stub）
    std::wstring pyPath = detail::searchExeOnPathW(L"python.exe", true);
    if (pyPath.empty()) {
        pyPath = detail::searchExeOnPathW(L"python3.exe", true);
    }
    if (pyPath.empty()) {
        pyPath = detail::findPythonInStandardDirsW();
    }
    probe("python", "Python", pyPath);

    // 5. AutoHotkey (v2 优先，兼容 v1)
    std::wstring ahkPath = detail::searchExeOnPathW(L"AutoHotkey64.exe");
    if (ahkPath.empty()) ahkPath = detail::searchExeOnPathW(L"AutoHotkey.exe");
    if (ahkPath.empty()) {
        ahkPath = detail::findFirstExistingCandidateW({
            L"%ProgramFiles%\\AutoHotkey\\v2\\AutoHotkey64.exe",
            L"%ProgramFiles%\\AutoHotkey\\AutoHotkey64.exe",
            L"%ProgramFiles%\\AutoHotkey\\AutoHotkey.exe",
            L"%ProgramFiles%\\AutoHotkey\\AutoHotkeyU64.exe",
            L"%LocalAppData%\\Programs\\AutoHotkey\\v2\\AutoHotkey64.exe",
        });
    }
    probe("ahk", "AutoHotkey", ahkPath);

    return out;
}

/// 根据规范与脚本扩展名解析最终使用的解释器 ID 与可执行文件路径
inline bool resolveExternalInterpreter(
    const ExternalScriptSpec& spec,
    std::string& outInterpreterId,
    std::wstring& outExePath,
    std::string* outErrorCode = nullptr) {
    outInterpreterId.clear();
    outExePath.clear();
    if (outErrorCode) outErrorCode->clear();

    const std::string requested = normalizeExternalInterpreter(spec.interpreter);
    const std::string effPathUtf8 = effectiveExternalInterpreterPath(spec);

    // 若显式指定了自定义解释器路径（externalInterpreterPath / interpreterPath），
    // 严格校验为安全存在的本地可执行路径并优先使用（覆盖系统 PATH）
    if (!effPathUtf8.empty()) {
        const std::wstring rawW = WinUtils::utf8ToWstring(effPathUtf8);
        if (hasUnsafeInterpreterPathChars(rawW)) {
            if (outErrorCode) *outErrorCode = "invalid_interpreter_path";
            return false;
        }
        const std::wstring explicitPathW = detail::scriptRunnerUnquoteW(detail::scriptRunnerExpandEnvW(rawW));
        if (!isSafeExecutablePathSyntaxW(explicitPathW)) {
            if (outErrorCode) *outErrorCode = "invalid_interpreter_path";
            return false;
        }
        if (detail::isRegularFileW(explicitPathW) && !detail::isWindowsAppsAliasStub(explicitPathW)) {
            outInterpreterId = (requested == "auto")
                ? inferInterpreterIdFromExePath(explicitPathW)
                : requested;
            outExePath = explicitPathW;
            return true;
        }
        if (outErrorCode) *outErrorCode = "interpreter_not_found:" + requested;
        return false;
    }

    if (requested == "custom") {
        if (outErrorCode) *outErrorCode = "interpreter_not_found:custom";
        return false;
    }

    const auto detected = detectInstalledInterpreters();
    auto findById = [&](std::string_view id) -> std::wstring {
        for (const auto& d : detected) {
            if (d.id == id && d.available && !d.path.empty()) {
                return WinUtils::utf8ToWstring(d.path);
            }
        }
        return {};
    };

    if (requested != "auto") {
        const std::wstring p = findById(requested);
        if (!p.empty()) {
            outInterpreterId = requested;
            outExePath = p;
            return true;
        }
        if (outErrorCode) *outErrorCode = "interpreter_not_found:" + requested;
        return false;
    }

    // auto 模式：先按外部脚本扩展名推断解释器
    if (!spec.scriptPath.empty()) {
        const std::filesystem::path sp = WinUtils::utf8ToPath(spec.scriptPath);
        const std::string ext = detail::scriptRunnerToLowerAscii(WinUtils::wstringToUtf8(sp.extension().wstring()));
        if (ext == ".ps1") {
            if (auto p = findById("pwsh"); !p.empty()) { outInterpreterId = "pwsh"; outExePath = p; return true; }
            if (auto p = findById("powershell"); !p.empty()) { outInterpreterId = "powershell"; outExePath = p; return true; }
        } else if (ext == ".js" || ext == ".mjs" || ext == ".cjs") {
            if (auto p = findById("node"); !p.empty()) { outInterpreterId = "node"; outExePath = p; return true; }
        } else if (ext == ".py") {
            if (auto p = findById("python"); !p.empty()) { outInterpreterId = "python"; outExePath = p; return true; }
        } else if (ext == ".ahk" || ext == ".ah2") {
            if (auto p = findById("ahk"); !p.empty()) { outInterpreterId = "ahk"; outExePath = p; return true; }
        }
    }

    for (const char* id : {"pwsh", "powershell", "node", "python", "ahk"}) {
        if (auto p = findById(id); !p.empty()) {
            outInterpreterId = id;
            outExePath = p;
            return true;
        }
    }
    if (outErrorCode) *outErrorCode = "interpreter_not_found:auto";
    return false;
}

/// 使用独立 UTF-8 匿名管道与 Job Object 超时保护静默运行外部脚本
inline ExternalScriptRunResult runExternalScriptWithPipe(
    const ExternalScriptSpec& spec,
    const std::string& stdinUtf8,
    const std::unordered_map<std::string, std::string>& envVars = {}) {
    ExternalScriptRunResult result;
    const auto startedAt = std::chrono::steady_clock::now();
    auto finishElapsed = [&]() {
        result.elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - startedAt).count();
    };

    const bool hasInlineCode = !detail::scriptRunnerTrimAscii(spec.scriptCode).empty();
    const std::string trimmedScriptPath = detail::scriptRunnerTrimAscii(spec.scriptPath);
    if (!hasInlineCode && trimmedScriptPath.empty()) {
        result.error = "external_script_empty";
        finishElapsed();
        return result;
    }

    std::string interpId;
    std::wstring exePathW;
    std::string resolveErr;
    if (!resolveExternalInterpreter(spec, interpId, exePathW, &resolveErr)) {
        result.error = resolveErr.empty()
            ? ("interpreter_not_found:" + normalizeExternalInterpreter(spec.interpreter))
            : resolveErr;
        finishElapsed();
        return result;
    }
    result.interpreterUsed = interpId;

    // 临时脚本与输入/输出回退文件（RAII 析构保证 0 残留）
    detail::ScopedTempFileCleanup tempScriptGuard;
    detail::ScopedTempFileCleanup tempInputGuard;
    detail::ScopedTempFileCleanup tempOutputGuard;

    std::wstring targetScriptPathW;
    if (hasInlineCode) {
        const std::wstring ext = detail::tempExtensionForInterpreter(interpId);
        tempScriptGuard.path = detail::makeUniqueScriptTempPath(L"t3k_wf_script", ext);
        std::ofstream ofs(tempScriptGuard.path, std::ios::binary | std::ios::trunc);
        if (!ofs) {
            result.error = "temp_script_write_failed";
            finishElapsed();
            return result;
        }
        // Windows PowerShell 5.1 读取 .ps1 时无 UTF-8 BOM 会按系统 ANSI 解码中文，写入 BOM 彻底规避乱码
        if (interpId == "powershell") {
            static constexpr unsigned char kUtf8Bom[3] = {0xEF, 0xBB, 0xBF};
            ofs.write(reinterpret_cast<const char*>(kUtf8Bom), 3);
        }
        ofs.write(spec.scriptCode.data(), static_cast<std::streamsize>(spec.scriptCode.size()));
        ofs.close();
        targetScriptPathW = tempScriptGuard.path.wstring();
    } else {
        targetScriptPathW = detail::scriptRunnerUnquoteW(
            detail::scriptRunnerExpandEnvW(WinUtils::utf8ToWstring(trimmedScriptPath)));
        if (!detail::isRegularFileW(targetScriptPathW)) {
            result.error = "script_file_not_found";
            finishElapsed();
            return result;
        }
    }

    // 为 AHK 及不便于使用标准管道的脚本写入只读临时输入/输出路径环境变量
    tempInputGuard.path = detail::makeUniqueScriptTempPath(L"t3k_wf_in", L".txt");
    tempOutputGuard.path = detail::makeUniqueScriptTempPath(L"t3k_wf_out", L".txt");
    {
        std::ofstream inFile(tempInputGuard.path, std::ios::binary | std::ios::trunc);
        if (inFile) {
            inFile.write(stdinUtf8.data(), static_cast<std::streamsize>(stdinUtf8.size()));
        }
    }

    std::unordered_map<std::string, std::string> mergedEnv = envVars;
    mergedEnv["PYTHONIOENCODING"] = "utf-8";
    mergedEnv["PYTHONUTF8"] = "1";
    mergedEnv["TOOLS3000_INPUT_FILE"] = WinUtils::pathToUtf8(tempInputGuard.path);
    mergedEnv["TOOLS3000_OUTPUT_FILE"] = WinUtils::pathToUtf8(tempOutputGuard.path);
    std::vector<wchar_t> envBlock = detail::buildMergedEnvironmentBlock(mergedEnv);

    // 构造命令行（全解释器静默且强制 UTF-8 编码）
    const std::wstring extraArgsW = WinUtils::utf8ToWstring(detail::scriptRunnerTrimAscii(spec.args));
    std::wstring cmdLine;
    if (interpId == "pwsh") {
        cmdLine = L"\"" + exePathW + L"\" -NoProfile -NonInteractive -ExecutionPolicy Bypass -File \"" +
                  targetScriptPathW + L"\"";
        if (!extraArgsW.empty()) cmdLine += L" " + extraArgsW;
    } else if (interpId == "powershell") {
        // 先切换 Console 输入/输出编码为 UTF-8（无 BOM）再执行脚本，彻底消除中文 Windows (CP936) 管道乱码
        const std::wstring escapedPsPath = detail::escapePowerShellSingleQuoted(targetScriptPathW);
        std::wstring psCmd =
            L"$u=[System.Text.UTF8Encoding]::new($false);"
            L"[Console]::InputEncoding=$u;"
            L"[Console]::OutputEncoding=$u;"
            L"$OutputEncoding=$u;"
            L"& '" + escapedPsPath + L"'";
        if (!extraArgsW.empty()) {
            psCmd += L" " + extraArgsW;
        }
        // Windows PowerShell 5.1 在 -Command 中执行 "& 'script.ps1'" 后默认不透传脚本内的 exit N 退出码，
        // 显式透传 $LASTEXITCODE 并在未设置退出码但 $? 为假时返回 1
        psCmd += L"; if ($null -ne $LASTEXITCODE -and $LASTEXITCODE -ne 0) { exit $LASTEXITCODE } elseif (-not $?) { exit 1 }";
        cmdLine = L"\"" + exePathW + L"\" -NoProfile -NonInteractive -ExecutionPolicy Bypass -Command \"" +
                  psCmd + L"\"";
    } else if (interpId == "python") {
        cmdLine = L"\"" + exePathW + L"\" -X utf8 \"" + targetScriptPathW + L"\"";
        if (!extraArgsW.empty()) cmdLine += L" " + extraArgsW;
    } else if (interpId == "node") {
        cmdLine = L"\"" + exePathW + L"\" \"" + targetScriptPathW + L"\"";
        if (!extraArgsW.empty()) cmdLine += L" " + extraArgsW;
    } else if (interpId == "ahk") {
        cmdLine = L"\"" + exePathW + L"\" /ErrorStdOut \"" + targetScriptPathW + L"\"";
        if (!extraArgsW.empty()) cmdLine += L" " + extraArgsW;
    } else {
        cmdLine = L"\"" + exePathW + L"\" \"" + targetScriptPathW + L"\"";
        if (!extraArgsW.empty()) cmdLine += L" " + extraArgsW;
    }

    // 创建 3 对独立匿名管道，仅子进程端可继承，父进程端显式剥离 HANDLE_FLAG_INHERIT 防泄漏
    SECURITY_ATTRIBUTES sa{};
    sa.nLength = sizeof(SECURITY_ATTRIBUTES);
    sa.lpSecurityDescriptor = nullptr;
    sa.bInheritHandle = TRUE;

    HANDLE rawInR = nullptr, rawInW = nullptr;
    HANDLE rawOutR = nullptr, rawOutW = nullptr;
    HANDLE rawErrR = nullptr, rawErrW = nullptr;

    if (!CreatePipe(&rawInR, &rawInW, &sa, 0) ||
        !CreatePipe(&rawOutR, &rawOutW, &sa, 0) ||
        !CreatePipe(&rawErrR, &rawErrW, &sa, 0)) {
        if (rawInR) CloseHandle(rawInR);
        if (rawInW) CloseHandle(rawInW);
        if (rawOutR) CloseHandle(rawOutR);
        if (rawOutW) CloseHandle(rawOutW);
        if (rawErrR) CloseHandle(rawErrR);
        if (rawErrW) CloseHandle(rawErrW);
        result.error = "pipe_create_failed";
        finishElapsed();
        return result;
    }

    detail::ScopedWinHandle hInRead(rawInR);
    detail::ScopedWinHandle hInWrite(rawInW);
    detail::ScopedWinHandle hOutRead(rawOutR);
    detail::ScopedWinHandle hOutWrite(rawOutW);
    detail::ScopedWinHandle hErrRead(rawErrR);
    detail::ScopedWinHandle hErrWrite(rawErrW);

    SetHandleInformation(hInWrite.handle, HANDLE_FLAG_INHERIT, 0);
    SetHandleInformation(hOutRead.handle, HANDLE_FLAG_INHERIT, 0);
    SetHandleInformation(hErrRead.handle, HANDLE_FLAG_INHERIT, 0);

    // 专属 Job Object（随关闭自动强杀整个派生进程树防僵尸进程）
    detail::ScopedWinHandle hJob(CreateJobObjectW(nullptr, nullptr));
    if (hJob.valid()) {
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION jeli{};
        jeli.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(hJob.handle, JobObjectExtendedLimitInformation, &jeli, sizeof(jeli));
    }

    STARTUPINFOW si{};
    si.cb = sizeof(STARTUPINFOW);
    si.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    si.hStdInput = hInRead.handle;
    si.hStdOutput = hOutWrite.handle;
    si.hStdError = hErrWrite.handle;

    PROCESS_INFORMATION pi{};
    std::vector<wchar_t> cmdBuf(cmdLine.begin(), cmdLine.end());
    cmdBuf.push_back(L'\0');

    const DWORD createFlags = CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED;
    const BOOL created = CreateProcessW(
        exePathW.c_str(),
        cmdBuf.data(),
        nullptr,
        nullptr,
        TRUE,
        createFlags,
        envBlock.data(),
        nullptr,
        &si,
        &pi);

    // 无论成功与否，立刻在父进程关闭子进程端管道句柄防止 EOF 死锁
    hInRead.reset();
    hOutWrite.reset();
    hErrWrite.reset();

    if (!created) {
        const DWORD err = GetLastError();
        hInWrite.reset();
        result.error = "create_process_failed:" + std::to_string(err);
        finishElapsed();
        return result;
    }

    detail::ScopedWinHandle hProcess(pi.hProcess);
    detail::ScopedWinHandle hThread(pi.hThread);

    if (hJob.valid()) {
        (void)AssignProcessToJobObject(hJob.handle, hProcess.handle);
    }
    ResumeThread(hThread.handle);

    // 后台并发读写线程：hInWrite 独占移交写线程，彻底杜绝并发 CloseHandle 竞态与匿名管道缓冲区死锁
    std::string stdoutRaw;
    std::string stderrRaw;
    std::atomic<bool> cancelWrite{false};

    std::thread outThread([&]() {
        detail::readPipeToBuffer(hOutRead.handle, stdoutRaw, kExternalScriptMaxPipeBytes);
    });
    std::thread errThread([&]() {
        detail::readPipeToBuffer(hErrRead.handle, stderrRaw, kExternalScriptMaxPipeBytes);
    });
    std::thread inThread([&, writerPipe = std::move(hInWrite)]() mutable {
        size_t offset = 0;
        while (offset < stdinUtf8.size() && !cancelWrite.load(std::memory_order_acquire)) {
            const DWORD chunkLen = static_cast<DWORD>(
                (std::min)(static_cast<size_t>(4096), stdinUtf8.size() - offset));
            DWORD written = 0;
            if (!WriteFile(writerPipe.handle, stdinUtf8.data() + offset, chunkLen, &written, nullptr) || written == 0) {
                break;
            }
            offset += written;
        }
        writerPipe.reset();
    });

    const DWORD timeoutMs = static_cast<DWORD>(clampExternalScriptTimeoutMs(spec.timeoutMs));
    const DWORD waitRes = WaitForSingleObject(hProcess.handle, timeoutMs);
    if (waitRes == WAIT_TIMEOUT) {
        result.timedOut = true;
        cancelWrite.store(true, std::memory_order_release);
        if (hJob.valid()) {
            TerminateJobObject(hJob.handle, 1);
        }
        TerminateProcess(hProcess.handle, 1);
        WaitForSingleObject(hProcess.handle, 1500);
    } else {
        DWORD code = 0;
        if (GetExitCodeProcess(hProcess.handle, &code)) {
            result.exitCode = static_cast<uint32_t>(code);
        }
    }

    // 关闭 Job 句柄进一步兜底释放残留孙进程，保证全部读写线程立即解除阻塞收到管道 EOF/BrokenPipe
    hJob.reset();

    if (inThread.joinable()) inThread.join();
    if (outThread.joinable()) outThread.join();
    if (errThread.joinable()) errThread.join();

    result.stdoutUtf8 = WinUtils::sanitizeUtf8(detail::stripSingleTrailingNewline(std::move(stdoutRaw)));
    result.stderrUtf8 = WinUtils::sanitizeUtf8(detail::stripSingleTrailingNewline(std::move(stderrRaw)));

    if (result.timedOut) {
        result.success = false;
        result.error = "external_script_timeout";
        finishElapsed();
        return result;
    }

    if (result.exitCode != 0) {
        result.success = false;
        const std::string errSnippet = detail::scriptRunnerTrimAscii(result.stderrUtf8);
        if (!errSnippet.empty()) {
            result.error = "external_script_failed: " + WinUtils::truncateUtf8Head(errSnippet, 240);
        } else {
            result.error = "external_script_exit_" + std::to_string(result.exitCode);
        }
        finishElapsed();
        return result;
    }

    // 若脚本通过 TOOLS3000_OUTPUT_FILE 输出结果且 stdout 为空，自动无缝回退读取
    if (result.stdoutUtf8.empty()) {
        std::error_code ec;
        if (std::filesystem::is_regular_file(tempOutputGuard.path, ec) &&
            std::filesystem::file_size(tempOutputGuard.path, ec) > 0) {
            std::ifstream outFile(tempOutputGuard.path, std::ios::binary);
            if (outFile) {
                std::string fileContent(
                    (std::istreambuf_iterator<char>(outFile)),
                    std::istreambuf_iterator<char>());
                if (fileContent.size() > kExternalScriptMaxPipeBytes) {
                    fileContent.resize(kExternalScriptMaxPipeBytes);
                }
                result.stdoutUtf8 = WinUtils::sanitizeUtf8(
                    detail::stripSingleTrailingNewline(std::move(fileContent)));
            }
        }
    }

    result.success = true;
    finishElapsed();
    return result;
}

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_COMMANDS_ACTIONSCRIPTRUNNER_H
