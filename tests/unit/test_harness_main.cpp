// ─────────────────────────────────────────────────────────────────────────────
// test_harness_main.cpp — Tools3000 多领域单元测试共享主入口 (GTest / GMock)
// ─────────────────────────────────────────────────────────────────────────────

#include "test_harness_hooks.h"

#include <gtest/gtest.h>
#include <windows.h>

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <mutex>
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
    const int ret = RUN_ALL_TESTS();
    tools3000::test_harness::runShutdownHooks();
    std::fflush(stdout);
    std::fflush(stderr);
    // 规避 Intel Iris Xe 用户态显卡驱动 (igd10um64xe.dll) 在混合 D3D11/Direct2D/DirectML 测试后
    // 于 ExitProcess -> DLL_PROCESS_DETACH 阶段等待已终止驱动辅助线程导致的永久自旋锁死
    TerminateProcess(GetCurrentProcess(), static_cast<UINT>(ret));
    return ret;
}
