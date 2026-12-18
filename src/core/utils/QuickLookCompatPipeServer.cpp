// ─────────────────────────────────────────────────────────────────────────────
// QuickLookCompatPipeServer.cpp — 标准 QuickLook 命名管道协议兼容服务端实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/QuickLookCompatPipeServer.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <sddl.h>
#include <tlhelp32.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <cwctype>
#include <vector>

namespace tools3000::core {

namespace {

constexpr DWORD kPipeOutBufferSize = 4096;
constexpr DWORD kPipeInBufferSize = 16384;
constexpr size_t kMaxPipeMessageBytes = 16384;
constexpr DWORD kPipeMaxInstances = 4;
constexpr DWORD kClientReadTimeoutMs = 1500;

std::string trimAscii(std::string_view sv) {
    size_t start = 0;
    while (start < sv.size() && (std::isspace(static_cast<unsigned char>(sv[start])) || sv[start] == '\0')) {
        ++start;
    }
    size_t end = sv.size();
    while (end > start && (std::isspace(static_cast<unsigned char>(sv[end - 1])) || sv[end - 1] == '\0')) {
        --end;
    }
    return std::string(sv.substr(start, end - start));
}

std::string toLowerAscii(std::string_view sv) {
    std::string out(sv);
    std::transform(out.begin(), out.end(), out.begin(), [](unsigned char ch) {
        return static_cast<char>(std::tolower(ch));
    });
    return out;
}

bool equalsInsensitiveW(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (std::towlower(a[i]) != std::towlower(b[i])) {
            return false;
        }
    }
    return true;
}

bool hasRunningProcessMatching(std::initializer_list<std::wstring_view> exeNames) noexcept {
    HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (snap == INVALID_HANDLE_VALUE) {
        return false;
    }
    bool found = false;
    PROCESSENTRY32W pe{};
    pe.dwSize = sizeof(pe);
    if (Process32FirstW(snap, &pe)) {
        do {
            const std::wstring_view procName(pe.szExeFile);
            for (const auto& target : exeNames) {
                if (equalsInsensitiveW(procName, target)) {
                    found = true;
                    break;
                }
            }
        } while (!found && Process32NextW(snap, &pe));
    }
    CloseHandle(snap);
    return found;
}

QuickLookPipeCommand classifyCommandToken(std::string_view tokenRaw) noexcept {
    std::string lower = toLowerAscii(trimAscii(tokenRaw));
    static constexpr std::string_view kPrefix = "quicklook.app.pipemessages.";
    if (lower.rfind(kPrefix, 0) == 0) {
        lower.erase(0, kPrefix.size());
    }
    if (lower == "toggle") return QuickLookPipeCommand::Toggle;
    if (lower == "switch") return QuickLookPipeCommand::Switch;
    if (lower == "invoke") return QuickLookPipeCommand::Invoke;
    if (lower == "close") return QuickLookPipeCommand::Close;
    if (lower == "forget") return QuickLookPipeCommand::Forget;
    if (lower == "runandclose") return QuickLookPipeCommand::RunAndClose;
    if (lower == "quit") return QuickLookPipeCommand::Quit;
    return QuickLookPipeCommand::Unknown;
}

std::wstring normalizeAbsolutePipePath(std::wstring rawPath) {
    // '|' 是 QuickLook v1 字段分隔符，也是 Windows 路径非法字符：防御性截断，
    // 避免 options 字段残留（如 "C:\\path\\file.png|/top,/pin"）混入路径。
    const size_t barPos = rawPath.find(L'|');
    if (barPos != std::wstring::npos) {
        rawPath.resize(barPos);
    }
    while (!rawPath.empty() && (std::iswspace(rawPath.front()) || rawPath.front() == L'\0')) {
        rawPath.erase(rawPath.begin());
    }
    while (!rawPath.empty() && (std::iswspace(rawPath.back()) || rawPath.back() == L'\0')) {
        rawPath.pop_back();
    }
    if (rawPath.size() >= 2 && rawPath.front() == L'"' && rawPath.back() == L'"') {
        rawPath = rawPath.substr(1, rawPath.size() - 2);
    }
    if (rawPath.empty()) return {};

    for (wchar_t& ch : rawPath) {
        if (ch == L'/') ch = L'\\';
    }
    if (rawPath.size() > 4 && rawPath.compare(0, 4, L"\\\\?\\") == 0) {
        rawPath.erase(0, 4);
    }

    const bool isDrivePath =
        rawPath.size() >= 3 && std::iswalpha(rawPath[0]) && rawPath[1] == L':' && rawPath[2] == L'\\';
    const bool isUncPath =
        rawPath.size() >= 5 && rawPath[0] == L'\\' && rawPath[1] == L'\\' && rawPath[2] != L'\\';
    if (!isDrivePath && !isUncPath) {
        return {};
    }
    return rawPath;
}

}  // namespace

QuickLookCompatPipeServer& QuickLookCompatPipeServer::instance() {
    static QuickLookCompatPipeServer inst;
    return inst;
}

QuickLookCompatPipeServer::QuickLookCompatPipeServer() = default;

QuickLookCompatPipeServer::~QuickLookCompatPipeServer() {
    stop();
}

void QuickLookCompatPipeServer::setMessageCallback(MessageCallback callback) {
    std::lock_guard lock(m_callbackMutex);
    m_callback = std::move(callback);
}

bool QuickLookCompatPipeServer::isRunning() const noexcept {
    return m_running.load(std::memory_order_acquire);
}

std::wstring QuickLookCompatPipeServer::pipeName() const {
    std::lock_guard lock(m_lifecycleMutex);
    return m_pipeName;
}

std::wstring QuickLookCompatPipeServer::queryCurrentUserSidString() {
    HANDLE hToken = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &hToken) || !hToken) {
        return {};
    }

    DWORD needed = 0;
    (void)GetTokenInformation(hToken, TokenUser, nullptr, 0, &needed);
    if (needed == 0 || needed > 4096) {
        CloseHandle(hToken);
        return {};
    }

    std::vector<BYTE> buf(needed);
    std::wstring result;
    if (GetTokenInformation(hToken, TokenUser, buf.data(), needed, &needed)) {
        const auto* tokenUser = reinterpret_cast<const TOKEN_USER*>(buf.data());
        LPWSTR sidStr = nullptr;
        if (tokenUser && tokenUser->User.Sid &&
            ConvertSidToStringSidW(tokenUser->User.Sid, &sidStr) && sidStr) {
            result.assign(sidStr);
            LocalFree(sidStr);
        }
    }
    CloseHandle(hToken);
    return result;
}

std::wstring QuickLookCompatPipeServer::buildPipeNameForSid(std::wstring_view userSid) {
    if (userSid.empty()) return {};
    std::wstring name = L"\\\\.\\pipe\\QuickLook.App.Pipe.";
    name.append(userSid);
    return name;
}

std::wstring QuickLookCompatPipeServer::buildPipeSddlForSid(std::wstring_view userSid) {
    if (userSid.empty()) return {};
    // 授予当前登录用户读写权限，并标注 Medium 完整性标签，允许非提权 explorer.exe / 酷呆桌面连接提权后的 Tools3000
    std::wstring sddl = L"D:(A;;GRGW;;;";
    sddl.append(userSid);
    sddl.append(L")S:(ML;;NW;;;ME)");
    return sddl;
}

bool QuickLookCompatPipeServer::parseMessageUtf8(
    std::string_view rawUtf8,
    QuickLookPipeMessage& outMessage) {
    outMessage = QuickLookPipeMessage{};
    if (rawUtf8.size() >= 3 &&
        static_cast<unsigned char>(rawUtf8[0]) == 0xEF &&
        static_cast<unsigned char>(rawUtf8[1]) == 0xBB &&
        static_cast<unsigned char>(rawUtf8[2]) == 0xBF) {
        rawUtf8.remove_prefix(3);
    }

    const std::string trimmed = trimAscii(rawUtf8);
    if (trimmed.empty()) {
        return false;
    }

    // QuickLook v1 协议行格式：<message>|<path>|<options>（options 可为空，
    // 因此路径字段后常紧跟一个 '|' 作为第三字段分隔符，例如 RustyFiles 发送的 "<path>|"）。
    // 路径只取第二个字段，忽略 options；同时兼容不带第三字段的 "<message>|<path>"。
    const size_t firstBar = trimmed.find('|');
    const std::string cmdPart = (firstBar == std::string::npos) ? trimmed : trimmed.substr(0, firstBar);
    std::string pathPart;
    if (firstBar != std::string::npos) {
        const size_t pathStart = firstBar + 1;
        const size_t secondBar = trimmed.find('|', pathStart);
        pathPart = (secondBar == std::string::npos)
            ? trimmed.substr(pathStart)
            : trimmed.substr(pathStart, secondBar - pathStart);
    }

    const QuickLookPipeCommand cmd = classifyCommandToken(cmdPart);
    if (cmd == QuickLookPipeCommand::Unknown) {
        return false;
    }

    outMessage.command = cmd;
    outMessage.rawCommand = WinUtils::utf8ToWstring(trimAscii(cmdPart));
    if (!pathPart.empty()) {
        outMessage.path = normalizeAbsolutePipePath(WinUtils::utf8ToWstring(pathPart));
    }
    return true;
}

bool QuickLookCompatPipeServer::isOriginalQuickLookProcessRunning() noexcept {
    return hasRunningProcessMatching({L"QuickLook.exe"});
}

bool QuickLookCompatPipeServer::isCoodeskerProcessRunning() noexcept {
    return hasRunningProcessMatching({L"coodesker.exe", L"coodesker64.exe", L"coodesker-x64.exe"});
}

bool QuickLookCompatPipeServer::start(bool onlyWhenCoodeskerDetected) {
    std::lock_guard lock(m_lifecycleMutex);
    if (m_running.load(std::memory_order_acquire)) {
        return true;
    }

    if (isOriginalQuickLookProcessRunning()) {
        LOG_INFO("QuickLookCompatPipeServer: original QuickLook.exe detected, yielding named pipe politely");
        return false;
    }
    if (onlyWhenCoodeskerDetected && !isCoodeskerProcessRunning()) {
        LOG_DEBUG("QuickLookCompatPipeServer: Coodesker not running, deferring compat pipe server startup");
        return false;
    }

    const std::wstring userSid = queryCurrentUserSidString();
    if (userSid.empty()) {
        LOG_WARN("QuickLookCompatPipeServer: failed to query current user SID, cannot create compat pipe");
        return false;
    }

    const std::wstring targetPipeName = buildPipeNameForSid(userSid);
    const std::wstring sddl = buildPipeSddlForSid(userSid);

    PSECURITY_DESCRIPTOR pSd = nullptr;
    if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.c_str(), SDDL_REVISION_1, &pSd, nullptr) || !pSd) {
        LOG_WARN("QuickLookCompatPipeServer: failed to build pipe security descriptor, err={}", GetLastError());
        return false;
    }

    SECURITY_ATTRIBUTES sa{};
    sa.nLength = sizeof(sa);
    sa.lpSecurityDescriptor = pSd;
    sa.bInheritHandle = FALSE;

    // 强制携带 FILE_FLAG_FIRST_PIPE_INSTANCE：若原版 QuickLook 或其他进程已占用，立即静默退让不抢占
    const DWORD openMode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE;
    const DWORD pipeMode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT;
    HANDLE hPipe = CreateNamedPipeW(
        targetPipeName.c_str(),
        openMode,
        pipeMode,
        kPipeMaxInstances,
        kPipeOutBufferSize,
        kPipeInBufferSize,
        0,
        &sa);
    const DWORD createErr = GetLastError();
    LocalFree(pSd);

    if (hPipe == INVALID_HANDLE_VALUE) {
        if (createErr == ERROR_ACCESS_DENIED || createErr == ERROR_PIPE_BUSY) {
            LOG_INFO("QuickLookCompatPipeServer: compat pipe already owned by another instance, yielding politely");
        } else {
            LOG_WARN("QuickLookCompatPipeServer: CreateNamedPipeW failed, err={}", createErr);
        }
        return false;
    }

    HANDLE stopEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!stopEvent) {
        CloseHandle(hPipe);
        LOG_WARN("QuickLookCompatPipeServer: CreateEventW failed, err={}", GetLastError());
        return false;
    }

    m_stopEvent = stopEvent;
    m_pipeName = targetPipeName;
    m_running.store(true, std::memory_order_release);

    if (m_worker.joinable()) {
        m_worker.join();
    }
    m_worker = std::thread([this, hPipe, stopEvent]() noexcept {
        serverLoop(hPipe, stopEvent);
    });

    LOG_INFO("QuickLookCompatPipeServer: listening on {}", WinUtils::wstringToUtf8(targetPipeName));
    return true;
}

void QuickLookCompatPipeServer::stop() {
    std::thread toJoin;
    HANDLE stopEventToClose = nullptr;
    {
        std::lock_guard lock(m_lifecycleMutex);
        m_running.store(false, std::memory_order_release);
        if (m_stopEvent) {
            SetEvent(m_stopEvent);
        }
        toJoin = std::move(m_worker);
        stopEventToClose = m_stopEvent;
        m_stopEvent = nullptr;
        m_pipeName.clear();
    }

    if (toJoin.joinable() && toJoin.get_id() != std::this_thread::get_id()) {
        toJoin.join();
    }
    if (stopEventToClose) {
        CloseHandle(stopEventToClose);
    }
}

void QuickLookCompatPipeServer::dispatchRawPayload(std::string_view payloadUtf8) {
    MessageCallback cb;
    {
        std::lock_guard lock(m_callbackMutex);
        cb = m_callback;
    }
    if (!cb) {
        return;
    }

    // 兼容单条无换行或同一连接内多行推送（逐行解析并派发）
    size_t pos = 0;
    while (pos <= payloadUtf8.size()) {
        const size_t nl = payloadUtf8.find('\n', pos);
        const std::string_view line = (nl == std::string_view::npos)
            ? payloadUtf8.substr(pos)
            : payloadUtf8.substr(pos, nl - pos);

        QuickLookPipeMessage parsed{};
        if (parseMessageUtf8(line, parsed)) {
            try {
                cb(parsed);
            } catch (const std::exception& ex) {
                LOG_WARN("QuickLookCompatPipeServer: callback threw exception: {}", ex.what());
            } catch (...) {
                LOG_WARN("QuickLookCompatPipeServer: callback threw unknown exception");
            }
        }

        if (nl == std::string_view::npos) {
            break;
        }
        pos = nl + 1;
    }
}

void QuickLookCompatPipeServer::serverLoop(HANDLE hPipe, HANDLE stopEvent) {
    HANDLE ioEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!ioEvent) {
        CloseHandle(hPipe);
        m_running.store(false, std::memory_order_release);
        return;
    }

    auto waitIoOrStop = [&](OVERLAPPED& ov, DWORD timeoutMs, DWORD& outTransferred) -> bool {
        outTransferred = 0;
        HANDLE handles[2] = {stopEvent, ioEvent};
        const DWORD waitCount = stopEvent ? 2u : 1u;
        HANDLE* waitList = stopEvent ? handles : &ioEvent;
        const DWORD res = WaitForMultipleObjects(waitCount, waitList, FALSE, timeoutMs);
        if (stopEvent && res == WAIT_OBJECT_0) {
            CancelIoEx(hPipe, &ov);
            (void)GetOverlappedResult(hPipe, &ov, &outTransferred, TRUE);
            return false;
        }
        const DWORD ioReadyCode = stopEvent ? (WAIT_OBJECT_0 + 1) : WAIT_OBJECT_0;
        if (res != ioReadyCode) {
            CancelIoEx(hPipe, &ov);
            (void)GetOverlappedResult(hPipe, &ov, &outTransferred, TRUE);
            return false;
        }
        return GetOverlappedResult(hPipe, &ov, &outTransferred, FALSE) != FALSE;
    };

    std::string messageBuf;
    messageBuf.reserve(512);
    std::array<char, 2048> chunkBuf{};

    while (m_running.load(std::memory_order_acquire)) {
        ResetEvent(ioEvent);
        OVERLAPPED connectOv{};
        connectOv.hEvent = ioEvent;

        BOOL connected = ConnectNamedPipe(hPipe, &connectOv);
        if (!connected) {
            const DWORD err = GetLastError();
            if (err == ERROR_PIPE_CONNECTED) {
                connected = TRUE;
            } else if (err == ERROR_IO_PENDING) {
                DWORD ignored = 0;
                connected = waitIoOrStop(connectOv, INFINITE, ignored) ? TRUE : FALSE;
            } else {
                if (!m_running.load(std::memory_order_acquire)) break;
                Sleep(30);
                continue;
            }
        }

        if (!connected || !m_running.load(std::memory_order_acquire)) {
            break;
        }

        messageBuf.clear();
        while (m_running.load(std::memory_order_acquire) && messageBuf.size() < kMaxPipeMessageBytes) {
            ResetEvent(ioEvent);
            OVERLAPPED readOv{};
            readOv.hEvent = ioEvent;

            const DWORD maxRead = static_cast<DWORD>(
                (std::min<size_t>)(chunkBuf.size(), kMaxPipeMessageBytes - messageBuf.size()));
            DWORD bytesRead = 0;
            const BOOL ok = ReadFile(hPipe, chunkBuf.data(), maxRead, &bytesRead, &readOv);
            if (!ok) {
                const DWORD err = GetLastError();
                if (err == ERROR_IO_PENDING) {
                    if (!waitIoOrStop(readOv, kClientReadTimeoutMs, bytesRead)) {
                        break;
                    }
                } else {
                    break;
                }
            }
            if (bytesRead == 0) {
                break;
            }
            messageBuf.append(chunkBuf.data(), bytesRead);
            if (messageBuf.find('\n') != std::string::npos) {
                break;
            }
        }

        if (!messageBuf.empty() && m_running.load(std::memory_order_acquire)) {
            dispatchRawPayload(messageBuf);
        }

        DisconnectNamedPipe(hPipe);
    }

    CloseHandle(ioEvent);
    CloseHandle(hPipe);
    m_running.store(false, std::memory_order_release);
    LOG_INFO("QuickLookCompatPipeServer: listener stopped cleanly");
}

}  // namespace tools3000::core
