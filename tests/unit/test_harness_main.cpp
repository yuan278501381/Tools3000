// ─────────────────────────────────────────────────────────────────────────────
// test_harness_main.cpp — Tools3000 多领域单元测试共享主入口 (GTest / GMock)
// ─────────────────────────────────────────────────────────────────────────────

#include "test_harness_hooks.h"

#include <gtest/gtest.h>
#include <windows.h>
#include <tlhelp32.h>
#include <dbghelp.h>

#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

namespace tools3000::test_harness {

namespace {
std::mutex& hookMutex() {
    static std::mutex mtx;
    return mtx;
}

std::vector<ShutdownHook>& hookRegistry() {
    static std::vector<ShutdownHook> hooks;
    return hooks;
}

std::wstring buildSymbolSearchPath() {
    wchar_t exeDir[MAX_PATH]{};
    if (GetModuleFileNameW(nullptr, exeDir, MAX_PATH) == 0) {
        return {};
    }
    std::wstring dir(exeDir);
    const size_t slash = dir.find_last_of(L"\\/");
    if (slash == std::wstring::npos) {
        return {};
    }
    dir.resize(slash);
    std::wstring searchPath = dir;
    searchPath += L";";
    searchPath += dir + L"\\plugins";
    const size_t parentSlash = dir.find_last_of(L"\\/");
    if (parentSlash != std::wstring::npos) {
        const std::wstring parentDir = dir.substr(0, parentSlash);
        const std::wstring cfgName = dir.substr(parentSlash + 1);
        searchPath += L";" + parentDir + L"\\plugins\\" + cfgName;
        searchPath += L";" + parentDir + L"\\plugins";
    }
    return searchPath;
}

std::string formatModuleOffset(DWORD64 addr) {
    HMODULE hMod = nullptr;
    if (GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            reinterpret_cast<LPCWSTR>(static_cast<uintptr_t>(addr)),
            &hMod) && hMod) {
        wchar_t modPath[MAX_PATH]{};
        const DWORD len = GetModuleFileNameW(hMod, modPath, MAX_PATH);
        const wchar_t* baseName = modPath;
        if (len > 0) {
            for (DWORD i = len; i > 0; --i) {
                if (modPath[i - 1] == L'\\' || modPath[i - 1] == L'/') {
                    baseName = modPath + i;
                    break;
                }
            }
        }
        char narrow[MAX_PATH]{};
        WideCharToMultiByte(CP_UTF8, 0, baseName, -1, narrow, static_cast<int>(sizeof(narrow)), nullptr, nullptr);
        const DWORD64 rva = addr - reinterpret_cast<DWORD64>(hMod);
        char out[320]{};
        std::snprintf(out, sizeof(out), "%s+0x%llX", narrow[0] ? narrow : "<mod>", static_cast<unsigned long long>(rva));
        return out;
    }
    char out[64]{};
    std::snprintf(out, sizeof(out), "0x%016llX", static_cast<unsigned long long>(addr));
    return out;
}

// ─────────────────────────────────────────────────────────────────────────────
// 活体多线程符号化调用栈诊断器 (World-Class Hang / Deadlock Stack Dumper)
//
// 零外部工具依赖，动态加载系统 dbghelp.dll 并复用与测试 EXE 同目录的 .pdb 符号：
//   1. 支持通过命名事件 Local\Tools3000TestStackDump_<PID> 由 CAT-TIA 超时前精准触发；
//   2. 在 CI 环境下通过 GTest EventListener 监测单用例卡顿 (>45s) 自动抓拍无损全线程栈快照；
//   3. 原生支持 x64 (AMD64) 与 ARM64 双架构条件编译。
// ─────────────────────────────────────────────────────────────────────────────
class LiveStackDumpGuard {
public:
    LiveStackDumpGuard() {
        const DWORD pid = GetCurrentProcessId();
        wchar_t reqName[96]{};
        wchar_t doneName[96]{};
        std::swprintf(reqName, std::size(reqName), L"Local\\Tools3000TestStackDump_%lu", pid);
        std::swprintf(doneName, std::size(doneName), L"Local\\Tools3000TestStackDumpDone_%lu", pid);

        m_mainTid = GetCurrentThreadId();
        m_reqEvent = CreateEventW(nullptr, FALSE, FALSE, reqName);
        m_doneEvent = CreateEventW(nullptr, FALSE, FALSE, doneName);
        m_stopEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
        m_stallThresholdMs = resolveStallThresholdMs();

        if (m_stopEvent) {
            m_watchdog = std::thread([this]() { watchdogLoop(); });
        }
    }

    ~LiveStackDumpGuard() {
        shutdown();
    }

    void shutdown() noexcept {
        if (m_stopEvent) {
            SetEvent(m_stopEvent);
        }
        if (m_watchdog.joinable()) {
            m_watchdog.join();
        }
        if (m_reqEvent) {
            CloseHandle(m_reqEvent);
            m_reqEvent = nullptr;
        }
        if (m_doneEvent) {
            CloseHandle(m_doneEvent);
            m_doneEvent = nullptr;
        }
        if (m_stopEvent) {
            CloseHandle(m_stopEvent);
            m_stopEvent = nullptr;
        }
    }

    void onTestStart(const char* suite, const char* name) {
        std::lock_guard<std::mutex> lock(m_stateMutex);
        m_activeTest = std::string(suite ? suite : "") + "." + std::string(name ? name : "");
        m_testStartTick = GetTickCount64();
        m_stallDumpedForCurrentTest = false;
    }

    void onTestEnd() {
        std::lock_guard<std::mutex> lock(m_stateMutex);
        m_activeTest.clear();
        m_testStartTick = 0;
        m_stallDumpedForCurrentTest = false;
    }

private:
    static ULONGLONG resolveStallThresholdMs() noexcept {
        wchar_t buf[32]{};
        if (GetEnvironmentVariableW(L"TOOLS3000_TEST_STALL_DUMP_SEC", buf, static_cast<DWORD>(std::size(buf))) > 0) {
            const long sec = _wtol(buf);
            if (sec > 0) {
                return static_cast<ULONGLONG>(sec) * 1000ULL;
            }
            return 0ULL;
        }
        auto isEnvTrue = [](const wchar_t* key) noexcept {
            wchar_t v[16]{};
            const DWORD n = GetEnvironmentVariableW(key, v, static_cast<DWORD>(std::size(v)));
            return n > 0 && (_wcsicmp(v, L"true") == 0 || _wcsicmp(v, L"1") == 0);
        };
        if (isEnvTrue(L"CI") || isEnvTrue(L"GITHUB_ACTIONS")) {
            return 45000ULL;
        }
        return 0ULL;
    }

    void dumpAllThreads(const char* reason) {
        std::lock_guard<std::mutex> dumpLock(m_dumpMutex);

        std::string activeTestCopy;
        ULONGLONG elapsedMs = 0;
        {
            std::lock_guard<std::mutex> lk(m_stateMutex);
            activeTestCopy = m_activeTest;
            if (m_testStartTick > 0) {
                elapsedMs = GetTickCount64() - m_testStartTick;
            }
        }

        const DWORD pid = GetCurrentProcessId();
        const DWORD selfTid = GetCurrentThreadId();

        std::fprintf(stderr,
            "\n[DIAG][STACK-DUMP-BEGIN] reason=%s pid=%lu activeTest=%s elapsedMs=%llu\n",
            reason ? reason : "unknown",
            static_cast<unsigned long>(pid),
            activeTestCopy.empty() ? "<none>" : activeTestCopy.c_str(),
            static_cast<unsigned long long>(elapsedMs));

        HMODULE hDbgHelp = LoadLibraryW(L"dbghelp.dll");
        using SymSetOptionsFn = DWORD(WINAPI*)(DWORD);
        using SymInitializeWFn = BOOL(WINAPI*)(HANDLE, PCWSTR, BOOL);
        using SymCleanupFn = BOOL(WINAPI*)(HANDLE);
        using StackWalk64Fn = BOOL(WINAPI*)(
            DWORD, HANDLE, HANDLE, LPSTACKFRAME64, PVOID,
            PREAD_PROCESS_MEMORY_ROUTINE64, PFUNCTION_TABLE_ACCESS_ROUTINE64,
            PGET_MODULE_BASE_ROUTINE64, PTRANSLATE_ADDRESS_ROUTINE64);
        using SymFromAddrFn = BOOL(WINAPI*)(HANDLE, DWORD64, PDWORD64, PSYMBOL_INFO);
        using SymGetLineFromAddr64Fn = BOOL(WINAPI*)(HANDLE, DWORD64, PDWORD, PIMAGEHLP_LINE64);

        auto pSymSetOptions = hDbgHelp ? reinterpret_cast<SymSetOptionsFn>(GetProcAddress(hDbgHelp, "SymSetOptions")) : nullptr;
        auto pSymInitW = hDbgHelp ? reinterpret_cast<SymInitializeWFn>(GetProcAddress(hDbgHelp, "SymInitializeW")) : nullptr;
        auto pSymCleanup = hDbgHelp ? reinterpret_cast<SymCleanupFn>(GetProcAddress(hDbgHelp, "SymCleanup")) : nullptr;
        auto pStackWalk64 = hDbgHelp ? reinterpret_cast<StackWalk64Fn>(GetProcAddress(hDbgHelp, "StackWalk64")) : nullptr;
        auto pSymFuncTable = hDbgHelp ? reinterpret_cast<PFUNCTION_TABLE_ACCESS_ROUTINE64>(GetProcAddress(hDbgHelp, "SymFunctionTableAccess64")) : nullptr;
        auto pSymModBase = hDbgHelp ? reinterpret_cast<PGET_MODULE_BASE_ROUTINE64>(GetProcAddress(hDbgHelp, "SymGetModuleBase64")) : nullptr;
        auto pSymFromAddr = hDbgHelp ? reinterpret_cast<SymFromAddrFn>(GetProcAddress(hDbgHelp, "SymFromAddr")) : nullptr;
        auto pSymGetLine = hDbgHelp ? reinterpret_cast<SymGetLineFromAddr64Fn>(GetProcAddress(hDbgHelp, "SymGetLineFromAddr64")) : nullptr;

        const HANDLE hProc = GetCurrentProcess();
        bool symReady = false;
        if (pSymSetOptions && pSymInitW && pStackWalk64 && pSymFuncTable && pSymModBase) {
            pSymSetOptions(SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS | SYMOPT_LOAD_LINES);
            const std::wstring symSearchPath = buildSymbolSearchPath();
            symReady = (pSymInitW(hProc, symSearchPath.empty() ? nullptr : symSearchPath.c_str(), TRUE) != FALSE);
        }

        HANDLE hSnap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if (hSnap != INVALID_HANDLE_VALUE) {
            THREADENTRY32 te{};
            te.dwSize = sizeof(te);
            int threadIdx = 0;
            if (Thread32First(hSnap, &te)) {
                do {
                    if (te.th32OwnerProcessID != pid || te.th32ThreadID == selfTid) {
                        continue;
                    }
                    HANDLE hThread = OpenThread(
                        THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION,
                        FALSE, te.th32ThreadID);
                    if (!hThread) {
                        std::fprintf(stderr, "  [Thread #%d tid=%lu] <OpenThread failed err=%lu>\n",
                            threadIdx++, static_cast<unsigned long>(te.th32ThreadID),
                            static_cast<unsigned long>(GetLastError()));
                        continue;
                    }

                    std::vector<DWORD64> frames;
                    frames.reserve(32);

                    if (SuspendThread(hThread) != static_cast<DWORD>(-1)) {
                        CONTEXT ctx{};
                        ctx.ContextFlags = CONTEXT_FULL;
                        if (GetThreadContext(hThread, &ctx)) {
                            if (symReady) {
                                STACKFRAME64 sf{};
#if defined(_M_ARM64)
                                const DWORD machineType = IMAGE_FILE_MACHINE_ARM64;
                                sf.AddrPC.Offset = ctx.Pc;
                                sf.AddrPC.Mode = AddrModeFlat;
                                sf.AddrFrame.Offset = ctx.Fp;
                                sf.AddrFrame.Mode = AddrModeFlat;
                                sf.AddrStack.Offset = ctx.Sp;
                                sf.AddrStack.Mode = AddrModeFlat;
#elif defined(_M_X64)
                                const DWORD machineType = IMAGE_FILE_MACHINE_AMD64;
                                sf.AddrPC.Offset = ctx.Rip;
                                sf.AddrPC.Mode = AddrModeFlat;
                                sf.AddrFrame.Offset = ctx.Rbp;
                                sf.AddrFrame.Mode = AddrModeFlat;
                                sf.AddrStack.Offset = ctx.Rsp;
                                sf.AddrStack.Mode = AddrModeFlat;
#else
                                const DWORD machineType = IMAGE_FILE_MACHINE_I386;
                                sf.AddrPC.Offset = ctx.Eip;
                                sf.AddrPC.Mode = AddrModeFlat;
                                sf.AddrFrame.Offset = ctx.Ebp;
                                sf.AddrFrame.Mode = AddrModeFlat;
                                sf.AddrStack.Offset = ctx.Esp;
                                sf.AddrStack.Mode = AddrModeFlat;
#endif
                                for (int depth = 0; depth < 32; ++depth) {
                                    if (!pStackWalk64(machineType, hProc, hThread, &sf, &ctx,
                                                      nullptr, pSymFuncTable, pSymModBase, nullptr)) {
                                        break;
                                    }
                                    if (sf.AddrPC.Offset == 0) {
                                        break;
                                    }
                                    frames.push_back(sf.AddrPC.Offset);
                                }
                            } else {
#if defined(_M_ARM64)
                                frames.push_back(ctx.Pc);
#elif defined(_M_X64)
                                frames.push_back(ctx.Rip);
#endif
                            }
                        }
                        ResumeThread(hThread);
                    }
                    CloseHandle(hThread);

                    // 恢复被挂起线程后再解析符号与输出日志，避免在持有目标线程锁时触碰堆或 I/O 锁死
                    std::fprintf(stderr, "  [Thread #%d tid=%lu%s frames=%zu]\n",
                        threadIdx++, static_cast<unsigned long>(te.th32ThreadID),
                        (te.th32ThreadID == m_mainTid) ? " MAIN" : "",
                        frames.size());
                    alignas(SYMBOL_INFO) unsigned char symBuf[sizeof(SYMBOL_INFO) + 256]{};
                    for (size_t fi = 0; fi < frames.size(); ++fi) {
                        const DWORD64 addr = frames[fi];
                        const std::string modOff = formatModuleOffset(addr);
                        std::string symText;
                        if (symReady && pSymFromAddr) {
                            auto* sym = reinterpret_cast<PSYMBOL_INFO>(symBuf);
                            std::memset(symBuf, 0, sizeof(symBuf));
                            sym->SizeOfStruct = sizeof(SYMBOL_INFO);
                            sym->MaxNameLen = 255;
                            DWORD64 disp = 0;
                            if (pSymFromAddr(hProc, addr, &disp, sym)) {
                                char lineBuf[384]{};
                                if (pSymGetLine) {
                                    IMAGEHLP_LINE64 lineInfo{};
                                    lineInfo.SizeOfStruct = sizeof(lineInfo);
                                    DWORD lineDisp = 0;
                                    if (pSymGetLine(hProc, addr, &lineDisp, &lineInfo) && lineInfo.FileName) {
                                        const char* fileBase = lineInfo.FileName;
                                        for (const char* p = lineInfo.FileName; *p; ++p) {
                                            if (*p == '\\' || *p == '/') fileBase = p + 1;
                                        }
                                        std::snprintf(lineBuf, sizeof(lineBuf), "%s+0x%llX (%s:%lu)",
                                            sym->Name, static_cast<unsigned long long>(disp),
                                            fileBase, static_cast<unsigned long>(lineInfo.LineNumber));
                                    } else {
                                        std::snprintf(lineBuf, sizeof(lineBuf), "%s+0x%llX",
                                            sym->Name, static_cast<unsigned long long>(disp));
                                    }
                                } else {
                                    std::snprintf(lineBuf, sizeof(lineBuf), "%s+0x%llX",
                                        sym->Name, static_cast<unsigned long long>(disp));
                                }
                                symText = lineBuf;
                            }
                        }
                        if (!symText.empty()) {
                            std::fprintf(stderr, "    #%02zu %s  [%s]\n", fi, symText.c_str(), modOff.c_str());
                        } else {
                            std::fprintf(stderr, "    #%02zu %s\n", fi, modOff.c_str());
                        }
                    }
                } while (Thread32Next(hSnap, &te));
            }
            CloseHandle(hSnap);
        }

        if (symReady && pSymCleanup) {
            pSymCleanup(hProc);
        }
        if (hDbgHelp) {
            FreeLibrary(hDbgHelp);
        }
        std::fprintf(stderr, "[DIAG][STACK-DUMP-END]\n");
        std::fflush(stderr);
    }

    void watchdogLoop() {
        HANDLE handles[2]{m_stopEvent, m_reqEvent};
        const DWORD count = m_reqEvent ? 2u : 1u;
        while (true) {
            const DWORD waitMs = (m_stallThresholdMs > 0) ? 1000u : INFINITE;
            const DWORD wr = WaitForMultipleObjects(count, handles, FALSE, waitMs);
            if (wr == WAIT_OBJECT_0) {
                break;
            }
            if (count == 2u && wr == WAIT_OBJECT_0 + 1) {
                dumpAllThreads("external-timeout-request");
                if (m_doneEvent) {
                    SetEvent(m_doneEvent);
                }
                continue;
            }
            if (wr == WAIT_TIMEOUT && m_stallThresholdMs > 0) {
                bool shouldDump = false;
                {
                    std::lock_guard<std::mutex> lk(m_stateMutex);
                    if (!m_activeTest.empty() && !m_stallDumpedForCurrentTest && m_testStartTick > 0) {
                        if (GetTickCount64() - m_testStartTick >= m_stallThresholdMs) {
                            m_stallDumpedForCurrentTest = true;
                            shouldDump = true;
                        }
                    }
                }
                if (shouldDump) {
                    dumpAllThreads("single-test-stall-watchdog");
                }
            }
        }
    }

    DWORD m_mainTid = 0;
    HANDLE m_reqEvent = nullptr;
    HANDLE m_doneEvent = nullptr;
    HANDLE m_stopEvent = nullptr;
    ULONGLONG m_stallThresholdMs = 0;
    std::mutex m_stateMutex;
    std::mutex m_dumpMutex;
    std::string m_activeTest;
    ULONGLONG m_testStartTick = 0;
    bool m_stallDumpedForCurrentTest = false;
    std::thread m_watchdog;
};

class StallTrackingListener final : public ::testing::EmptyTestEventListener {
public:
    explicit StallTrackingListener(LiveStackDumpGuard& guard) : m_guard(guard) {}

    void OnTestStart(const ::testing::TestInfo& info) override {
        m_guard.onTestStart(info.test_suite_name(), info.name());
    }

    void OnTestEnd(const ::testing::TestInfo&) override {
        m_guard.onTestEnd();
    }

private:
    LiveStackDumpGuard& m_guard;
};

LONG WINAPI crashStackDumpFilter(EXCEPTION_POINTERS* ep) {
    if (!ep || !ep->ExceptionRecord || !ep->ContextRecord) {
        return EXCEPTION_CONTINUE_SEARCH;
    }
    const DWORD code = ep->ExceptionRecord->ExceptionCode;
    const void* addr = ep->ExceptionRecord->ExceptionAddress;
    std::fprintf(stderr, "\n[CRASH] Unhandled SEH exception code=0x%08lX addr=%p tid=%lu\n",
                 static_cast<unsigned long>(code), addr,
                 static_cast<unsigned long>(GetCurrentThreadId()));

    HMODULE hDbg = LoadLibraryW(L"dbghelp.dll");
    using SymInitFn = BOOL(WINAPI*)(HANDLE, PCWSTR, BOOL);
    using SymSetOptFn = DWORD(WINAPI*)(DWORD);
    using StackWalkFn = BOOL(WINAPI*)(DWORD, HANDLE, HANDLE, LPSTACKFRAME64, PVOID,
                                      PREAD_PROCESS_MEMORY_ROUTINE64, PFUNCTION_TABLE_ACCESS_ROUTINE64,
                                      PGET_MODULE_BASE_ROUTINE64, PTRANSLATE_ADDRESS_ROUTINE64);
    using SymFromAddrFn = BOOL(WINAPI*)(HANDLE, DWORD64, PDWORD64, PSYMBOL_INFO);
    using SymGetLineFn = BOOL(WINAPI*)(HANDLE, DWORD64, PDWORD, PIMAGEHLP_LINE64);
    if (hDbg) {
        auto pSetOpt = reinterpret_cast<SymSetOptFn>(GetProcAddress(hDbg, "SymSetOptions"));
        auto pInit = reinterpret_cast<SymInitFn>(GetProcAddress(hDbg, "SymInitializeW"));
        auto pWalk = reinterpret_cast<StackWalkFn>(GetProcAddress(hDbg, "StackWalk64"));
        auto pFuncTbl = reinterpret_cast<PFUNCTION_TABLE_ACCESS_ROUTINE64>(GetProcAddress(hDbg, "SymFunctionTableAccess64"));
        auto pModBase = reinterpret_cast<PGET_MODULE_BASE_ROUTINE64>(GetProcAddress(hDbg, "SymGetModuleBase64"));
        auto pFromAddr = reinterpret_cast<SymFromAddrFn>(GetProcAddress(hDbg, "SymFromAddr"));
        auto pGetLine = reinterpret_cast<SymGetLineFn>(GetProcAddress(hDbg, "SymGetLineFromAddr64"));
        if (pSetOpt && pInit && pWalk && pFuncTbl && pModBase) {
            HANDLE hProc = GetCurrentProcess();
            pSetOpt(SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS | SYMOPT_LOAD_LINES);
            const std::wstring symSearchPath = buildSymbolSearchPath();
            pInit(hProc, symSearchPath.empty() ? nullptr : symSearchPath.c_str(), TRUE);
            CONTEXT ctx = *ep->ContextRecord;
            STACKFRAME64 sf{};
#if defined(_M_ARM64)
            const DWORD machine = IMAGE_FILE_MACHINE_ARM64;
            sf.AddrPC.Offset = ctx.Pc; sf.AddrFrame.Offset = ctx.Fp; sf.AddrStack.Offset = ctx.Sp;
#else
            const DWORD machine = IMAGE_FILE_MACHINE_AMD64;
            sf.AddrPC.Offset = ctx.Rip; sf.AddrFrame.Offset = ctx.Rbp; sf.AddrStack.Offset = ctx.Rsp;
#endif
            sf.AddrPC.Mode = sf.AddrFrame.Mode = sf.AddrStack.Mode = AddrModeFlat;
            for (int f = 0; f < 32; ++f) {
                if (!pWalk(machine, hProc, GetCurrentThread(), &sf, &ctx, nullptr, pFuncTbl, pModBase, nullptr) ||
                    sf.AddrPC.Offset == 0) break;
                const std::string modOff = formatModuleOffset(sf.AddrPC.Offset);
                char symBuf[sizeof(SYMBOL_INFO) + 256]{};
                auto* sym = reinterpret_cast<SYMBOL_INFO*>(symBuf);
                sym->SizeOfStruct = sizeof(SYMBOL_INFO);
                sym->MaxNameLen = 255;
                DWORD64 disp = 0;
                const char* name = (pFromAddr && pFromAddr(hProc, sf.AddrPC.Offset, &disp, sym)) ? sym->Name : "<unknown>";
                IMAGEHLP_LINE64 ln{};
                ln.SizeOfStruct = sizeof(ln);
                DWORD lineDisp = 0;
                if (pGetLine && pGetLine(hProc, sf.AddrPC.Offset, &lineDisp, &ln)) {
                    std::fprintf(stderr, "  #%02d %s %s (%s:%lu)\n", f,
                                 modOff.c_str(), name, ln.FileName, ln.LineNumber);
                } else {
                    std::fprintf(stderr, "  #%02d %s %s\n", f,
                                 modOff.c_str(), name);
                }
            }
        }
    }
    std::fflush(stderr);
    return EXCEPTION_CONTINUE_SEARCH;
}

} // namespace

void registerShutdownHook(ShutdownHook hook) noexcept {
    if (!hook) return;
    std::lock_guard<std::mutex> lock(hookMutex());
    hookRegistry().push_back(hook);
}

void runShutdownHooks() noexcept {
    std::vector<ShutdownHook> hooksCopy;
    {
        std::lock_guard<std::mutex> lock(hookMutex());
        hooksCopy = hookRegistry();
    }
    for (auto it = hooksCopy.rbegin(); it != hooksCopy.rend(); ++it) {
        try {
            (*it)();
        } catch (...) {
        }
    }
}

} // namespace tools3000::test_harness

int main(int argc, char** argv) {
    // 进程自派生断路器：若测试可执行文件被误传宿主子进程 Worker 参数，立即拒绝执行，杜绝 Fork Bomb
    for (int i = 1; i < argc; ++i) {
        if (!argv[i]) continue;
        if (std::strstr(argv[i], "-worker") != nullptr ||
            std::strcmp(argv[i], "--lifecycle-test-instance") == 0) {
            std::fprintf(stderr, "[ERROR] Refusing to run unit test binary as host worker: %s\n", argv[i]);
            return 2;
        }
    }

    // 禁用无头 Windows / CI 环境下的隐形系统错误框与 CRT 中止弹窗（WER / 严重错误框），
    // 防止单测进程发生未处理异常或 abort 时被不可见弹窗无限期挂起
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
    SetUnhandledExceptionFilter(tools3000::test_harness::crashStackDumpFilter);
#ifdef _MSC_VER
    _set_abort_behavior(0, _WRITE_ABORT_MSG | _CALL_REPORTFAULT);
#endif

    // 强制标准输出/错误流为无缓冲模式：在重定向至管道（CI / CAT-TIA）时逐行实时刷盘，
    // 确保每个 [ RUN      ] Suite.Test 立即落入日志，绝不因 4KB 块缓冲而吞噬定位现场
    std::setvbuf(stdout, nullptr, _IONBF, 0);
    std::setvbuf(stderr, nullptr, _IONBF, 0);

    // 阻断任何测试派生的子进程（如 Shell 缩略图宿主或 Explorer 辅助进程）继承 CTest 匿名管道写端句柄，
    // 彻底根除测试进程 0 码退出后父进程仍阻塞等待管道 EOF 的句柄泄漏陷阱
    if (HANDLE hOut = GetStdHandle(STD_OUTPUT_HANDLE); hOut && hOut != INVALID_HANDLE_VALUE) {
        SetHandleInformation(hOut, HANDLE_FLAG_INHERIT, 0);
    }
    if (HANDLE hErr = GetStdHandle(STD_ERROR_HANDLE); hErr && hErr != INVALID_HANDLE_VALUE) {
        SetHandleInformation(hErr, HANDLE_FLAG_INHERIT, 0);
    }

    // 注入测试模式环境变量，彻底熔断对宿主操作系统计划任务与自启动注册表的物理写入
    SetEnvironmentVariableW(L"TOOLS3000_TEST_MODE", L"1");
    _wputenv(L"TOOLS3000_TEST_MODE=1");

    ::testing::InitGoogleTest(&argc, argv);

    tools3000::test_harness::LiveStackDumpGuard stackDumpGuard;
    auto& listeners = ::testing::UnitTest::GetInstance()->listeners();
    listeners.Append(new tools3000::test_harness::StallTrackingListener(stackDumpGuard));

    const int ret = RUN_ALL_TESTS();
    stackDumpGuard.shutdown();
    tools3000::test_harness::runShutdownHooks();
    std::fflush(stdout);
    std::fflush(stderr);
    // 规避 Intel Iris Xe 用户态显卡驱动 (igd10um64xe.dll) 在混合 D3D11/Direct2D/DirectML 测试后
    // 于 ExitProcess -> DLL_PROCESS_DETACH 阶段等待已终止驱动辅助线程导致的永久自旋锁死
    TerminateProcess(GetCurrentProcess(), static_cast<UINT>(ret));
    return ret;
}
