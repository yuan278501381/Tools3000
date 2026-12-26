#include "OutOfProcessIFilterRunner.h"
#include "ContentSearchPolicy.h"
#include "WindowsIFilterExtractor.h"
#include "../PipeClientAuth.h"

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <ole2.h>
#include <spdlog/spdlog.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdlib>
#include <cstring>
#include <cwctype>
#include <filesystem>
#include <mutex>
#include <optional>
#include <string>
#include <vector>

namespace tools3000::service::content {

namespace {

constexpr size_t kMaxRequestPathUtf8Bytes = 65536u;
constexpr size_t kMaxRequestExtUtf8Bytes = 64u;
constexpr size_t kPipeReadChunkBytes = 16384u;

#pragma pack(push, 1)
struct IFilterWorkerRequestHeader {
    uint32_t magic = kIFilterWorkerProtocolMagicReq;
    uint32_t version = kIFilterWorkerProtocolVersion;
    uint64_t inheritedFileHandleValue = 0;
    uint64_t fileSizeBytes = 0;
    uint32_t timeoutMs = kDefaultIFilterWorkerTimeoutMs;
    uint32_t flags = 0;
    uint32_t pathUtf8Bytes = 0;
    uint32_t extUtf8Bytes = 0;
};

struct IFilterWorkerResponseHeader {
    uint32_t magic = kIFilterWorkerProtocolMagicResp;
    uint32_t version = kIFilterWorkerProtocolVersion;
    uint32_t status = kIFilterWorkerStatusNoText;
    uint32_t textUtf8Bytes = 0;
};
#pragma pack(pop)

std::atomic<bool> g_insideIFilterWorkerProcess{false};

std::mutex g_launchOverrideMutex;
std::optional<IFilterWorkerLaunchOverride> g_launchOverrideForTest;

class WorkerConcurrencyGate {
public:
    class ScopedSlot {
    public:
        ScopedSlot() noexcept = default;
        ScopedSlot(WorkerConcurrencyGate* gate, bool acquired) noexcept
            : m_gate(gate), m_acquired(acquired) {}
        ~ScopedSlot() noexcept { release(); }
        ScopedSlot(const ScopedSlot&) = delete;
        ScopedSlot& operator=(const ScopedSlot&) = delete;
        ScopedSlot(ScopedSlot&& other) noexcept
            : m_gate(other.m_gate), m_acquired(other.m_acquired) {
            other.m_gate = nullptr;
            other.m_acquired = false;
        }
        ScopedSlot& operator=(ScopedSlot&& other) noexcept {
            if (this != &other) {
                release();
                m_gate = other.m_gate;
                m_acquired = other.m_acquired;
                other.m_gate = nullptr;
                other.m_acquired = false;
            }
            return *this;
        }
        [[nodiscard]] bool acquired() const noexcept { return m_acquired; }
        void release() noexcept {
            if (m_gate && m_acquired) {
                m_gate->releaseOne();
                m_acquired = false;
            }
        }

    private:
        WorkerConcurrencyGate* m_gate = nullptr;
        bool m_acquired = false;
    };

    ScopedSlot acquireUntil(const CancellationCheck& isCancelled, ULONGLONG deadlineTick) {
        std::unique_lock<std::mutex> lock(m_mutex);
        while (m_active >= kMaxIFilterWorkerConcurrency) {
            if (isCancelled && isCancelled()) {
                return {};
            }
            const ULONGLONG now = GetTickCount64();
            if (now >= deadlineTick) {
                return {};
            }
            const ULONGLONG remain = deadlineTick - now;
            const auto slice = std::chrono::milliseconds(
                (std::min<ULONGLONG>)(remain, static_cast<ULONGLONG>(kIFilterWorkerPollSliceMs)));
            m_cv.wait_for(lock, slice, [&]() {
                return m_active < kMaxIFilterWorkerConcurrency;
            });
        }
        ++m_active;
        return ScopedSlot(this, true);
    }

private:
    void releaseOne() noexcept {
        try {
            {
                std::lock_guard<std::mutex> lock(m_mutex);
                if (m_active > 0u) {
                    --m_active;
                }
            }
            m_cv.notify_one();
        } catch (...) {
        }
    }

    std::mutex m_mutex;
    std::condition_variable m_cv;
    size_t m_active = 0u;
};

WorkerConcurrencyGate& workerConcurrencyGate() {
    static WorkerConcurrencyGate gate;
    return gate;
}

struct ScopedWinHandle {
    HANDLE h = nullptr;
    ScopedWinHandle() noexcept = default;
    explicit ScopedWinHandle(HANDLE handle) noexcept : h(handle) {}
    ~ScopedWinHandle() noexcept { reset(); }
    ScopedWinHandle(const ScopedWinHandle&) = delete;
    ScopedWinHandle& operator=(const ScopedWinHandle&) = delete;
    void reset(HANDLE next = nullptr) noexcept {
        if (h && h != INVALID_HANDLE_VALUE) {
            CloseHandle(h);
        }
        h = next;
    }
    [[nodiscard]] bool valid() const noexcept {
        return h != nullptr && h != INVALID_HANDLE_VALUE;
    }
};

struct ScopedProcThreadAttrList {
    std::vector<uint8_t> storage;
    LPPROC_THREAD_ATTRIBUTE_LIST list = nullptr;

    ~ScopedProcThreadAttrList() noexcept {
        if (list) {
            DeleteProcThreadAttributeList(list);
            list = nullptr;
        }
    }

    bool initWithHandleList(std::vector<HANDLE>& handles) {
        if (handles.empty()) return false;
        SIZE_T attrSize = 0;
        InitializeProcThreadAttributeList(nullptr, 1, 0, &attrSize);
        if (attrSize == 0) return false;
        storage.resize(attrSize);
        auto* rawList = reinterpret_cast<LPPROC_THREAD_ATTRIBUTE_LIST>(storage.data());
        if (!InitializeProcThreadAttributeList(rawList, 1, 0, &attrSize)) {
            return false;
        }
        list = rawList;
        if (!UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                handles.data(),
                handles.size() * sizeof(HANDLE),
                nullptr,
                nullptr)) {
            DeleteProcThreadAttributeList(list);
            list = nullptr;
            return false;
        }
        return true;
    }
};

struct ScopedRevertToSelfAndRestore {
    HANDLE savedThreadToken = nullptr;
    bool reverted = false;

    explicit ScopedRevertToSelfAndRestore(HANDLE hThreadToken) noexcept
        : savedThreadToken(hThreadToken) {
        if (savedThreadToken != nullptr) {
            reverted = (RevertToSelf() != FALSE);
        }
    }

    ~ScopedRevertToSelfAndRestore() noexcept {
        if (reverted && savedThreadToken != nullptr) {
            (void)SetThreadToken(nullptr, savedThreadToken);
        }
    }

    ScopedRevertToSelfAndRestore(const ScopedRevertToSelfAndRestore&) = delete;
    ScopedRevertToSelfAndRestore& operator=(const ScopedRevertToSelfAndRestore&) = delete;
};

std::string wideToUtf8(std::wstring_view ws) {
    if (ws.empty()) return {};
    const int needed = WideCharToMultiByte(
        CP_UTF8, 0, ws.data(), static_cast<int>(ws.size()), nullptr, 0, nullptr, nullptr);
    if (needed <= 0) return {};
    std::string out(static_cast<size_t>(needed), '\0');
    const int written = WideCharToMultiByte(
        CP_UTF8, 0, ws.data(), static_cast<int>(ws.size()), out.data(), needed, nullptr, nullptr);
    if (written <= 0) return {};
    out.resize(static_cast<size_t>(written));
    return out;
}

std::wstring utf8ToWide(std::string_view utf8) {
    if (utf8.empty()) return {};
    const int needed = MultiByteToWideChar(
        CP_UTF8, 0, utf8.data(), static_cast<int>(utf8.size()), nullptr, 0);
    if (needed <= 0) return {};
    std::wstring out(static_cast<size_t>(needed), L'\0');
    const int written = MultiByteToWideChar(
        CP_UTF8, 0, utf8.data(), static_cast<int>(utf8.size()), out.data(), needed);
    if (written <= 0) return {};
    out.resize(static_cast<size_t>(written));
    return out;
}

bool equalsAsciiIgnoreCaseW(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        const wchar_t ca = (a[i] >= L'A' && a[i] <= L'Z') ? static_cast<wchar_t>(a[i] + 32) : a[i];
        const wchar_t cb = (b[i] >= L'A' && b[i] <= L'Z') ? static_cast<wchar_t>(b[i] + 32) : b[i];
        if (ca != cb) return false;
    }
    return true;
}

std::optional<IFilterWorkerLaunchOverride> resolveWorkerLaunchSpec() {
    {
        std::lock_guard<std::mutex> lock(g_launchOverrideMutex);
        if (g_launchOverrideForTest.has_value() && !g_launchOverrideForTest->executablePath.empty()) {
            return g_launchOverrideForTest;
        }
    }

    std::wstring selfPath(MAX_PATH, L'\0');
    for (;;) {
        const DWORD len = GetModuleFileNameW(nullptr, selfPath.data(), static_cast<DWORD>(selfPath.size()));
        if (len == 0) return std::nullopt;
        if (len < selfPath.size() - 1) {
            selfPath.resize(len);
            break;
        }
        if (selfPath.size() >= 32768u) return std::nullopt;
        selfPath.resize(selfPath.size() * 2u);
    }

    const std::filesystem::path selfFs(selfPath);
    if (equalsAsciiIgnoreCaseW(selfFs.filename().wstring(), L"Tools3000_Service.exe")) {
        return IFilterWorkerLaunchOverride{
            .executablePath = selfPath,
            .arguments = kIFilterWorkerCliFlag,
            .useRawArguments = false,
        };
    }

    std::error_code ec;
    const std::filesystem::path siblingService = selfFs.parent_path() / L"Tools3000_Service.exe";
    if (std::filesystem::is_regular_file(siblingService, ec) && !ec) {
        return IFilterWorkerLaunchOverride{
            .executablePath = siblingService.wstring(),
            .arguments = kIFilterWorkerCliFlag,
            .useRawArguments = false,
        };
    }

    return std::nullopt;
}

HANDLE createSandboxedJobForWorker() noexcept {
    HANDLE hJob = CreateJobObjectW(nullptr, nullptr);
    if (!hJob) return nullptr;

    JOBOBJECT_EXTENDED_LIMIT_INFORMATION extLimits{};
    extLimits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE |
        JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION |
        JOB_OBJECT_LIMIT_PROCESS_MEMORY;
    extLimits.ProcessMemoryLimit = kIFilterWorkerMemoryLimitBytes;

    if (!SetInformationJobObject(hJob, JobObjectExtendedLimitInformation, &extLimits, sizeof(extLimits))) {
        // 极少数受限容器环境若拒绝进程内存限额，降级保留 KILL_ON_JOB_CLOSE + DIE_ON_UNHANDLED_EXCEPTION
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION fallbackLimits{};
        fallbackLimits.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE |
            JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION;
        if (!SetInformationJobObject(
                hJob, JobObjectExtendedLimitInformation, &fallbackLimits, sizeof(fallbackLimits))) {
            CloseHandle(hJob);
            return nullptr;
        }
    }

    JOBOBJECT_BASIC_UI_RESTRICTIONS uiLimits{};
    uiLimits.UIRestrictionsClass = JOB_OBJECT_UILIMIT_ALL;
    (void)SetInformationJobObject(hJob, JobObjectBasicUIRestrictions, &uiLimits, sizeof(uiLimits));
    return hJob;
}

bool writeAllToHandle(HANDLE hOut, const void* data, size_t totalBytes) noexcept {
    const auto* ptr = static_cast<const uint8_t*>(data);
    size_t offset = 0;
    while (offset < totalBytes) {
        const DWORD chunk = static_cast<DWORD>(
            (std::min<size_t>)(totalBytes - offset, 65536u));
        DWORD written = 0;
        if (!WriteFile(hOut, ptr + offset, chunk, &written, nullptr) || written == 0) {
            return false;
        }
        offset += static_cast<size_t>(written);
    }
    return true;
}

bool readExactFromHandle(HANDLE hIn, void* data, size_t totalBytes) noexcept {
    auto* ptr = static_cast<uint8_t*>(data);
    size_t offset = 0;
    while (offset < totalBytes) {
        const DWORD chunk = static_cast<DWORD>(
            (std::min<size_t>)(totalBytes - offset, 65536u));
        DWORD readNow = 0;
        if (!ReadFile(hIn, ptr + offset, chunk, &readNow, nullptr) || readNow == 0) {
            return false;
        }
        offset += static_cast<size_t>(readNow);
    }
    return true;
}

void drainAvailablePipeBytes(
    HANDLE hPipeRead,
    std::vector<uint8_t>& outBuf,
    size_t maxBytes,
    bool& outOverflowed
) {
    uint8_t chunk[kPipeReadChunkBytes];
    for (;;) {
        DWORD avail = 0;
        if (!PeekNamedPipe(hPipeRead, nullptr, 0, nullptr, &avail, nullptr) || avail == 0) {
            break;
        }
        const DWORD toRead = static_cast<DWORD>((std::min<DWORD>)(avail, static_cast<DWORD>(sizeof(chunk))));
        DWORD bytesRead = 0;
        if (!ReadFile(hPipeRead, chunk, toRead, &bytesRead, nullptr) || bytesRead == 0) {
            break;
        }
        if (outBuf.size() + static_cast<size_t>(bytesRead) <= maxBytes) {
            outBuf.insert(outBuf.end(), chunk, chunk + bytesRead);
        } else {
            outOverflowed = true;
            // 继续排空防止子进程写阻塞，但不无限扩大内存
        }
    }
}

bool tryParseWorkerResponse(
    const std::vector<uint8_t>& raw,
    uint32_t& outStatus,
    std::wstring& outText
) {
    outStatus = kIFilterWorkerStatusError;
    outText.clear();
    if (raw.size() < sizeof(IFilterWorkerResponseHeader)) {
        return false;
    }
    IFilterWorkerResponseHeader hdr{};
    std::memcpy(&hdr, raw.data(), sizeof(hdr));
    if (hdr.magic != kIFilterWorkerProtocolMagicResp ||
        hdr.version != kIFilterWorkerProtocolVersion) {
        return false;
    }
    if (hdr.textUtf8Bytes > kMaxIFilterWorkerResponseBytes ||
        raw.size() < sizeof(IFilterWorkerResponseHeader) + static_cast<size_t>(hdr.textUtf8Bytes)) {
        return false;
    }
    outStatus = hdr.status;
    if (hdr.status == kIFilterWorkerStatusOk && hdr.textUtf8Bytes > 0) {
        const std::string_view utf8View(
            reinterpret_cast<const char*>(raw.data() + sizeof(IFilterWorkerResponseHeader)),
            static_cast<size_t>(hdr.textUtf8Bytes));
        outText = utf8ToWide(utf8View);
    }
    return true;
}

bool spawnIsolatedWorkerProcess(
    const IFilterWorkerLaunchOverride& launchSpec,
    HANDLE hStdinRead,
    HANDLE hStdoutWrite,
    HANDLE hChildFile,
    PROCESS_INFORMATION& outPi,
    bool& outAllowPathFallback
) {
    ZeroMemory(&outPi, sizeof(outPi));
    outAllowPathFallback = false;

    std::vector<HANDLE> inheritHandles;
    inheritHandles.reserve(3);
    inheritHandles.push_back(hStdinRead);
    inheritHandles.push_back(hStdoutWrite);
    if (hChildFile != nullptr && hChildFile != INVALID_HANDLE_VALUE) {
        inheritHandles.push_back(hChildFile);
    }

    ScopedProcThreadAttrList attrList;
    if (!attrList.initWithHandleList(inheritHandles)) {
        return false;
    }

    STARTUPINFOEXW siEx{};
    siEx.StartupInfo.cb = sizeof(siEx);
    siEx.StartupInfo.dwFlags = STARTF_USESTDHANDLES | STARTF_USESHOWWINDOW;
    siEx.StartupInfo.wShowWindow = SW_HIDE;
    siEx.StartupInfo.hStdInput = hStdinRead;
    siEx.StartupInfo.hStdOutput = hStdoutWrite;
    siEx.StartupInfo.hStdError = nullptr;
    siEx.lpAttributeList = attrList.list;

    std::wstring cmdLine = L"\"" + launchSpec.executablePath + L"\"";
    if (!launchSpec.arguments.empty()) {
        cmdLine.push_back(L' ');
        cmdLine += launchSpec.arguments;
    } else if (!launchSpec.useRawArguments) {
        cmdLine.push_back(L' ');
        cmdLine += kIFilterWorkerCliFlag;
    }

    const std::wstring workDir = std::filesystem::path(launchSpec.executablePath).parent_path().wstring();

    auto invokeCreate = [&](HANDLE hToken, bool useBreakaway) -> bool {
        DWORD flags = CREATE_NO_WINDOW | CREATE_SUSPENDED | EXTENDED_STARTUPINFO_PRESENT;
        if (useBreakaway) {
            flags |= CREATE_BREAKAWAY_FROM_JOB;
        }
        std::wstring mutableCmd = cmdLine;
        PROCESS_INFORMATION pi{};
        BOOL ok = FALSE;
        if (hToken != nullptr) {
            ok = CreateProcessAsUserW(
                hToken,
                launchSpec.executablePath.c_str(),
                mutableCmd.data(),
                nullptr,
                nullptr,
                TRUE,
                flags,
                nullptr,
                workDir.empty() ? nullptr : workDir.c_str(),
                &siEx.StartupInfo,
                &pi);
        } else {
            ok = CreateProcessW(
                launchSpec.executablePath.c_str(),
                mutableCmd.data(),
                nullptr,
                nullptr,
                TRUE,
                flags,
                nullptr,
                workDir.empty() ? nullptr : workDir.c_str(),
                &siEx.StartupInfo,
                &pi);
        }
        if (!ok) return false;
        outPi = pi;
        return true;
    };

    auto tryWithOptionalBreakaway = [&](HANDLE hToken) -> bool {
        if (invokeCreate(hToken, /*useBreakaway=*/true)) return true;
        return invokeCreate(hToken, /*useBreakaway=*/false);
    };

    const bool isLocalSystem = tools3000::service::pipe_auth::isCurrentProcessLocalSystem();

    // 路径 1：若当前线程正处于客户端模拟态（Session 0 LocalSystem 服务查询线程），
    // 先取出模拟令牌转为剥夺特权的客户端主令牌，临时 RevertToSelf 后以客户端身份创建隔离 Worker，
    // 立即恢复原模拟态。如此子进程天然与发起用户同权，绝不以 LocalSystem 运行第三方 COM IFilter。
    HANDLE rawThreadToken = nullptr;
    if (OpenThreadToken(
            GetCurrentThread(),
            TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_IMPERSONATE,
            TRUE,
            &rawThreadToken)) {
        ScopedWinHandle threadToken(rawThreadToken);
        HANDLE rawPrimary = nullptr;
        if (DuplicateTokenEx(
                threadToken.h,
                MAXIMUM_ALLOWED,
                nullptr,
                SecurityImpersonation,
                TokenPrimary,
                &rawPrimary)) {
            ScopedWinHandle clientPrimary(rawPrimary);
            ScopedWinHandle launchToken;
            HANDLE rawRestricted = nullptr;
            if (CreateRestrictedToken(
                    clientPrimary.h,
                    DISABLE_MAX_PRIVILEGE,
                    0, nullptr, 0, nullptr, 0, nullptr,
                    &rawRestricted)) {
                launchToken.reset(rawRestricted);
            }
            const HANDLE effectiveClientToken = launchToken.valid() ? launchToken.h : clientPrimary.h;
            ScopedRevertToSelfAndRestore revertGuard(threadToken.h);
            if (tryWithOptionalBreakaway(effectiveClientToken)) {
                outAllowPathFallback = true;
                return true;
            }
        }
    }

    // 路径 2：LocalSystem 服务若客户端主令牌启动失败，降级为剥夺全部特权的受限令牌，
    // 且强制关闭 IPersistFile 路径回退（仅允许纯流式读取已通过客户端 ACL 校验的只读继承句柄）。
    if (isLocalSystem) {
        HANDLE rawProcToken = nullptr;
        if (OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY, &rawProcToken)) {
            ScopedWinHandle procToken(rawProcToken);
            HANDLE rawRestrictedSys = nullptr;
            if (CreateRestrictedToken(
                    procToken.h,
                    DISABLE_MAX_PRIVILEGE,
                    0, nullptr, 0, nullptr, 0, nullptr,
                    &rawRestrictedSys)) {
                ScopedWinHandle restrictedSys(rawRestrictedSys);
                if (tryWithOptionalBreakaway(restrictedSys.h)) {
                    outAllowPathFallback = false;
                    return true;
                }
            }
        }
        if (tryWithOptionalBreakaway(nullptr)) {
            outAllowPathFallback = false;
            return true;
        }
        return false;
    }

    // 路径 3：非 SYSTEM 同用户便携模式或单元测试进程，受控启动并继承当前用户 ACL 边界
    if (tryWithOptionalBreakaway(nullptr)) {
        outAllowPathFallback = true;
        return true;
    }
    return false;
}

}  // namespace

bool isInsideIFilterWorkerProcess() noexcept {
    return g_insideIFilterWorkerProcess.load(std::memory_order_acquire);
}

bool isAbnormalIFilterWorkerExitCode(uint32_t exitCode) noexcept {
    if (exitCode == 0u || exitCode == STILL_ACTIVE) {
        return false;
    }
    return true;
}

ScopedIFilterWorkerLaunchOverrideForTest::ScopedIFilterWorkerLaunchOverrideForTest(
    IFilterWorkerLaunchOverride spec
) {
    std::lock_guard<std::mutex> lock(g_launchOverrideMutex);
    g_launchOverrideForTest = std::move(spec);
}

ScopedIFilterWorkerLaunchOverrideForTest::~ScopedIFilterWorkerLaunchOverrideForTest() noexcept {
    try {
        std::lock_guard<std::mutex> lock(g_launchOverrideMutex);
        g_launchOverrideForTest.reset();
    } catch (...) {
    }
}

OutOfProcessIFilterResult runOutOfProcessIFilterExtraction(
    void* hPinnedReadFile,
    const std::wstring& fileHintPath,
    std::wstring_view lowerExt,
    uint64_t fileSize,
    uint64_t lastWriteTime,
    const CancellationCheck& isCancelled,
    uint32_t timeoutMs
) {
    OutOfProcessIFilterResult result{};
    const auto startSteady = std::chrono::steady_clock::now();
    auto finishElapsed = [&]() noexcept {
        result.elapsedMs = static_cast<uint64_t>(
            std::chrono::duration_cast<std::chrono::milliseconds>(
                std::chrono::steady_clock::now() - startSteady).count());
    };

    try {
        if (isCancelled && isCancelled()) {
            result.outcome = OutOfProcessIFilterOutcome::Cancelled;
            finishElapsed();
            return result;
        }

        const uint32_t clampedTimeoutMs = std::clamp(
            timeoutMs, kMinIFilterWorkerTimeoutMs, kMaxIFilterWorkerTimeoutMs);
        const ULONGLONG hardDeadline = GetTickCount64() + static_cast<ULONGLONG>(clampedTimeoutMs);

        const auto launchSpec = resolveWorkerLaunchSpec();
        if (!launchSpec.has_value()) {
            result.outcome = OutOfProcessIFilterOutcome::WorkerUnavailable;
            finishElapsed();
            return result;
        }

        auto slot = workerConcurrencyGate().acquireUntil(isCancelled, hardDeadline);
        if (!slot.acquired()) {
            result.outcome = (isCancelled && isCancelled())
                ? OutOfProcessIFilterOutcome::Cancelled
                : OutOfProcessIFilterOutcome::TimedOut;
            finishElapsed();
            return result;
        }

        SECURITY_ATTRIBUTES sa{};
        sa.nLength = sizeof(sa);
        sa.bInheritHandle = TRUE;

        HANDLE rawStdinRead = nullptr;
        HANDLE rawStdinWrite = nullptr;
        if (!CreatePipe(&rawStdinRead, &rawStdinWrite, &sa, 0)) {
            result.outcome = OutOfProcessIFilterOutcome::IoOrProtocolError;
            finishElapsed();
            return result;
        }
        ScopedWinHandle stdinRead(rawStdinRead);
        ScopedWinHandle stdinWrite(rawStdinWrite);
        (void)SetHandleInformation(stdinWrite.h, HANDLE_FLAG_INHERIT, 0);

        HANDLE rawStdoutRead = nullptr;
        HANDLE rawStdoutWrite = nullptr;
        if (!CreatePipe(&rawStdoutRead, &rawStdoutWrite, &sa, 0)) {
            result.outcome = OutOfProcessIFilterOutcome::IoOrProtocolError;
            finishElapsed();
            return result;
        }
        ScopedWinHandle stdoutRead(rawStdoutRead);
        ScopedWinHandle stdoutWrite(rawStdoutWrite);
        (void)SetHandleInformation(stdoutRead.h, HANDLE_FLAG_INHERIT, 0);

        ScopedWinHandle childFile;
        const HANDLE srcFile = static_cast<HANDLE>(hPinnedReadFile);
        if (srcFile != nullptr && srcFile != INVALID_HANDLE_VALUE) {
            HANDLE dupHandle = nullptr;
            if (DuplicateHandle(
                    GetCurrentProcess(),
                    srcFile,
                    GetCurrentProcess(),
                    &dupHandle,
                    FILE_GENERIC_READ | SYNCHRONIZE,
                    TRUE,
                    0)) {
                childFile.reset(dupHandle);
            }
        }

        ScopedWinHandle job(createSandboxedJobForWorker());
        if (!job.valid()) {
            result.outcome = OutOfProcessIFilterOutcome::IoOrProtocolError;
            finishElapsed();
            return result;
        }

        PROCESS_INFORMATION pi{};
        bool allowPathFallback = false;
        if (!spawnIsolatedWorkerProcess(
                *launchSpec,
                stdinRead.h,
                stdoutWrite.h,
                childFile.h,
                pi,
                allowPathFallback)) {
            result.outcome = OutOfProcessIFilterOutcome::WorkerUnavailable;
            finishElapsed();
            return result;
        }

        ScopedWinHandle childProcess(pi.hProcess);
        ScopedWinHandle childThread(pi.hThread);

        if (!AssignProcessToJobObject(job.h, childProcess.h)) {
            TerminateProcess(childProcess.h, kIFilterWorkerTimeoutExitCode);
            (void)WaitForSingleObject(childProcess.h, kIFilterWorkerTerminateWaitMs);
            result.outcome = OutOfProcessIFilterOutcome::IoOrProtocolError;
            finishElapsed();
            return result;
        }

        const uint64_t inheritedHandleVal = childFile.valid()
            ? static_cast<uint64_t>(reinterpret_cast<uintptr_t>(childFile.h))
            : 0ULL;

        ResumeThread(childThread.h);
        childThread.reset();

        // 立即关闭父进程侧的子端句柄，确保子进程崩溃/退出时 stdoutRead 立刻收到 BROKEN_PIPE
        stdinRead.reset();
        stdoutWrite.reset();
        childFile.reset();

        // 发送极简紧凑请求帧（总长 < 64 KB，单次写完即关 stdin 写端，0 管道死锁）
        std::string pathUtf8 = wideToUtf8(fileHintPath);
        if (pathUtf8.size() > kMaxRequestPathUtf8Bytes) {
            pathUtf8.resize(kMaxRequestPathUtf8Bytes);
        }
        std::string extUtf8 = wideToUtf8(lowerExt);
        if (extUtf8.size() > kMaxRequestExtUtf8Bytes) {
            extUtf8.resize(kMaxRequestExtUtf8Bytes);
        }

        IFilterWorkerRequestHeader req{};
        req.magic = kIFilterWorkerProtocolMagicReq;
        req.version = kIFilterWorkerProtocolVersion;
        req.inheritedFileHandleValue = inheritedHandleVal;
        req.fileSizeBytes = fileSize;
        req.timeoutMs = clampedTimeoutMs;
        req.flags = allowPathFallback ? kIFilterWorkerFlagAllowPathFallback : 0u;
        req.pathUtf8Bytes = static_cast<uint32_t>(pathUtf8.size());
        req.extUtf8Bytes = static_cast<uint32_t>(extUtf8.size());

        (void)writeAllToHandle(stdinWrite.h, &req, sizeof(req));
        if (!pathUtf8.empty()) {
            (void)writeAllToHandle(stdinWrite.h, pathUtf8.data(), pathUtf8.size());
        }
        if (!extUtf8.empty()) {
            (void)writeAllToHandle(stdinWrite.h, extUtf8.data(), extUtf8.size());
        }
        stdinWrite.reset();

        std::vector<uint8_t> responseBytes;
        responseBytes.reserve(4096u);
        bool responseOverflowed = false;
        bool cancelled = false;
        bool timedOut = false;

        for (;;) {
            drainAvailablePipeBytes(
                stdoutRead.h,
                responseBytes,
                sizeof(IFilterWorkerResponseHeader) + kMaxIFilterWorkerResponseBytes,
                responseOverflowed);

            DWORD availCheck = 0;
            if (!PeekNamedPipe(stdoutRead.h, nullptr, 0, nullptr, &availCheck, nullptr)) {
                const DWORD err = GetLastError();
                if (err == ERROR_BROKEN_PIPE || err == ERROR_PIPE_NOT_CONNECTED) {
                    break;
                }
                break;
            }
            if (availCheck > 0) {
                continue;
            }

            if (isCancelled && isCancelled()) {
                cancelled = true;
                break;
            }
            if (GetTickCount64() >= hardDeadline) {
                timedOut = true;
                break;
            }

            const DWORD waitRes = WaitForSingleObject(childProcess.h, kIFilterWorkerPollSliceMs);
            if (waitRes == WAIT_OBJECT_0) {
                drainAvailablePipeBytes(
                    stdoutRead.h,
                    responseBytes,
                    sizeof(IFilterWorkerResponseHeader) + kMaxIFilterWorkerResponseBytes,
                    responseOverflowed);
                break;
            }
        }

        if (cancelled || timedOut) {
            const uint32_t termCode = cancelled
                ? kIFilterWorkerCancelExitCode
                : kIFilterWorkerTimeoutExitCode;
            TerminateJobObject(job.h, termCode);
            (void)WaitForSingleObject(childProcess.h, kIFilterWorkerTerminateWaitMs);
            result.exitCode = termCode;
            result.outcome = cancelled
                ? OutOfProcessIFilterOutcome::Cancelled
                : OutOfProcessIFilterOutcome::TimedOut;
            finishElapsed();

            if (timedOut) {
                SlowFileCircuitBreaker::instance().recordSlowFile(
                    fileHintPath, fileSize, lastWriteTime, result.elapsedMs, GetTickCount64());
                result.circuitBreakerTripped = true;
                spdlog::warn(
                    "Out-of-process IFilter worker timed out and was terminated: ext={}, sizeBytes={}, timeoutMs={}, elapsedMs={}",
                    extractSanitizedExtensionUtf8(fileHintPath),
                    fileSize,
                    clampedTimeoutMs,
                    result.elapsedMs);
            }
            return result;
        }

        // 管道已闭合，给予短暂优雅退出宽限读取最终退出码；若坏 COM DLL 卡死在 DllMain 退场则直接 Job 强杀
        if (WaitForSingleObject(childProcess.h, kIFilterWorkerExitGraceMs) != WAIT_OBJECT_0) {
            TerminateJobObject(job.h, 0u);
            (void)WaitForSingleObject(childProcess.h, kIFilterWorkerTerminateWaitMs);
        }

        DWORD rawExitCode = 0;
        if (GetExitCodeProcess(childProcess.h, &rawExitCode)) {
            result.exitCode = static_cast<uint32_t>(rawExitCode);
        }

        uint32_t respStatus = kIFilterWorkerStatusError;
        std::wstring parsedText;
        const bool validFrame = !responseOverflowed &&
            tryParseWorkerResponse(responseBytes, respStatus, parsedText);

        finishElapsed();

        if (validFrame && respStatus == kIFilterWorkerStatusOk && !parsedText.empty()) {
            result.extractedText = std::move(parsedText);
            result.outcome = OutOfProcessIFilterOutcome::ExtractedOk;
            if (isAbnormalIFilterWorkerExitCode(result.exitCode)) {
                spdlog::warn(
                    "Out-of-process IFilter worker exited abnormally after delivering text: ext={}, sizeBytes={}, exitCode=0x{:08X}, elapsedMs={}",
                    extractSanitizedExtensionUtf8(fileHintPath),
                    fileSize,
                    result.exitCode,
                    result.elapsedMs);
            }
            return result;
        }

        if (isAbnormalIFilterWorkerExitCode(result.exitCode)) {
            result.outcome = OutOfProcessIFilterOutcome::WorkerCrashed;
            SlowFileCircuitBreaker::instance().recordSlowFile(
                fileHintPath, fileSize, lastWriteTime, result.elapsedMs, GetTickCount64());
            result.circuitBreakerTripped = true;
            spdlog::warn(
                "Out-of-process IFilter worker crashed safely (service unaffected): ext={}, sizeBytes={}, exitCode=0x{:08X}, elapsedMs={}; tripped circuit breaker",
                extractSanitizedExtensionUtf8(fileHintPath),
                fileSize,
                result.exitCode,
                result.elapsedMs);
            return result;
        }

        if (validFrame && respStatus == kIFilterWorkerStatusNoText) {
            result.outcome = OutOfProcessIFilterOutcome::NoText;
        } else {
            result.outcome = OutOfProcessIFilterOutcome::IoOrProtocolError;
        }
        return result;
    } catch (...) {
        result.outcome = OutOfProcessIFilterOutcome::IoOrProtocolError;
        finishElapsed();
        return result;
    }
}

int runOutOfProcessIFilterWorkerEntry() noexcept {
    // 彻底抑制系统崩溃弹窗 / WerFault 模态框 / abort 对话框，保障毒丸 COM IFilter 秒死不挂起
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    _set_abort_behavior(0, _WRITE_ABORT_MSG | _CALL_REPORTFAULT);

    struct ScopedWorkerFlag {
        ScopedWorkerFlag() noexcept {
            g_insideIFilterWorkerProcess.store(true, std::memory_order_release);
        }
        ~ScopedWorkerFlag() noexcept {
            g_insideIFilterWorkerProcess.store(false, std::memory_order_release);
        }
    } workerFlagGuard;

    try {
        HANDLE hIn = GetStdHandle(STD_INPUT_HANDLE);
        HANDLE hOut = GetStdHandle(STD_OUTPUT_HANDLE);
        if (!hIn || hIn == INVALID_HANDLE_VALUE || !hOut || hOut == INVALID_HANDLE_VALUE) {
            ExitProcess(1);
        }

        IFilterWorkerRequestHeader req{};
        if (!readExactFromHandle(hIn, &req, sizeof(req)) ||
            req.magic != kIFilterWorkerProtocolMagicReq ||
            req.version != kIFilterWorkerProtocolVersion ||
            req.pathUtf8Bytes > kMaxRequestPathUtf8Bytes ||
            req.extUtf8Bytes > kMaxRequestExtUtf8Bytes) {
            ExitProcess(2);
        }

        std::string pathUtf8(req.pathUtf8Bytes, '\0');
        if (req.pathUtf8Bytes > 0 && !readExactFromHandle(hIn, pathUtf8.data(), pathUtf8.size())) {
            ExitProcess(2);
        }
        std::string extUtf8(req.extUtf8Bytes, '\0');
        if (req.extUtf8Bytes > 0 && !readExactFromHandle(hIn, extUtf8.data(), extUtf8.size())) {
            ExitProcess(2);
        }

        const std::wstring fileHintPath = utf8ToWide(pathUtf8);
        HANDLE hInheritedFile = reinterpret_cast<HANDLE>(
            static_cast<uintptr_t>(req.inheritedFileHandleValue));
        ScopedWinHandle ownedInheritedFile(
            (hInheritedFile != nullptr && hInheritedFile != INVALID_HANDLE_VALUE)
                ? hInheritedFile
                : nullptr);

        // 单次 STA COM 公寓初始化：整个短命 Worker 生命周期仅初始化一次，不反复卸载重建
        const HRESULT hrCo = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        const bool coInitialized = SUCCEEDED(hrCo);

        std::wstring extractedText;
        bool ok = false;
        if (ownedInheritedFile.valid()) {
            const uint32_t effectiveTimeout = std::clamp(
                req.timeoutMs, kMinIFilterWorkerTimeoutMs, kMaxIFilterWorkerTimeoutMs);
            ok = WindowsIFilterExtractor::extractViaSystemIFilterInWorkerProcess(
                ownedInheritedFile.h,
                fileHintPath,
                (req.flags & kIFilterWorkerFlagAllowPathFallback) != 0u,
                effectiveTimeout,
                extractedText);
        }

        // 先释放文件句柄，确保不占用用户文件
        ownedInheritedFile.reset();

        std::string outUtf8;
        if (ok && !extractedText.empty()) {
            outUtf8 = wideToUtf8(extractedText);
            if (outUtf8.size() > kMaxIFilterWorkerResponseBytes) {
                outUtf8.resize(kMaxIFilterWorkerResponseBytes);
                while (!outUtf8.empty() && (static_cast<uint8_t>(outUtf8.back()) & 0xC0u) == 0x80u) {
                    outUtf8.pop_back();
                }
            }
        }

        IFilterWorkerResponseHeader resp{};
        resp.magic = kIFilterWorkerProtocolMagicResp;
        resp.version = kIFilterWorkerProtocolVersion;
        resp.status = (!outUtf8.empty()) ? kIFilterWorkerStatusOk : kIFilterWorkerStatusNoText;
        resp.textUtf8Bytes = static_cast<uint32_t>(outUtf8.size());

        (void)writeAllToHandle(hOut, &resp, sizeof(resp));
        if (!outUtf8.empty()) {
            (void)writeAllToHandle(hOut, outUtf8.data(), outUtf8.size());
        }
        FlushFileBuffers(hOut);
        CloseHandle(hOut);

        if (coInitialized) {
            CoUninitialize();
        }
        ExitProcess(0);
    } catch (...) {
        ExitProcess(3);
    }
    return 0;
}

}  // namespace tools3000::service::content
