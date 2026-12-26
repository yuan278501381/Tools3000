#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OutOfProcessIFilterRunner — 进程外短命隔离 COM IFilter 工作进程运行器
//
// 职责：
//   1. 彻底切断 Tools3000_Service.exe 主进程内直接加载 query.dll / 第三方 COM IFilter，
//      根治第三方 IFilter 触发 ucrtbase!abort() / __fastfail (0xC0000409) 秒杀搜索服务；
//   2. 每次提取以 Job Object（KILL_ON_JOB_CLOSE + 256 MiB 内存硬限 + UI 隔离）和
//      PROC_THREAD_ATTRIBUTE_HANDLE_LIST 精确白名单句柄继承拉起短命子进程
//      `Tools3000_Service.exe --ifilter-worker`；
//   3. 支持硬超时强杀回收、取消快速响应、非零退出码崩溃检测与 SlowFileCircuitBreaker 毒丸熔断。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SERVICE_CONTENT_OUTOFPROCESSIFILTERRUNNER_H
#define TOOLS3000_SERVICE_CONTENT_OUTOFPROCESSIFILTERRUNNER_H

#include "IContentExtractor.h"

#include <cstddef>
#include <cstdint>
#include <string>
#include <string_view>

namespace tools3000::service::content {

// ── 常量契约（零硬编码）───────────────────────────────────────────────────────
inline constexpr uint32_t kDefaultIFilterWorkerTimeoutMs = 900u;
inline constexpr uint32_t kMinIFilterWorkerTimeoutMs = 150u;
inline constexpr uint32_t kMaxIFilterWorkerTimeoutMs = 3000u;
inline constexpr size_t kIFilterWorkerMemoryLimitBytes = 256ULL * 1024ULL * 1024ULL;
inline constexpr size_t kMaxIFilterWorkerResponseBytes = 32ULL * 1024ULL * 1024ULL;
inline constexpr size_t kMaxIFilterWorkerConcurrency = 2u;
inline constexpr uint32_t kIFilterWorkerPollSliceMs = 15u;
inline constexpr uint32_t kIFilterWorkerExitGraceMs = 50u;
inline constexpr uint32_t kIFilterWorkerTerminateWaitMs = 200u;

inline constexpr uint32_t kIFilterWorkerProtocolMagicReq = 0x54334946u;   // "T3IF"
inline constexpr uint32_t kIFilterWorkerProtocolMagicResp = 0x54334F4Bu;  // "T3OK"
inline constexpr uint32_t kIFilterWorkerProtocolVersion = 1u;

inline constexpr uint32_t kIFilterWorkerFlagAllowPathFallback = 1u << 0;

inline constexpr uint32_t kIFilterWorkerStatusOk = 0u;
inline constexpr uint32_t kIFilterWorkerStatusNoText = 1u;
inline constexpr uint32_t kIFilterWorkerStatusError = 2u;

inline constexpr uint32_t kIFilterWorkerTimeoutExitCode = 0xE0003001u;
inline constexpr uint32_t kIFilterWorkerCancelExitCode = 0xE0003002u;

inline constexpr wchar_t kIFilterWorkerCliFlag[] = L"--ifilter-worker";

enum class OutOfProcessIFilterOutcome : uint8_t {
    ExtractedOk = 0,
    NoText = 1,
    Cancelled = 2,
    TimedOut = 3,
    WorkerCrashed = 4,
    WorkerUnavailable = 5,
    IoOrProtocolError = 6,
};

struct OutOfProcessIFilterResult {
    OutOfProcessIFilterOutcome outcome = OutOfProcessIFilterOutcome::NoText;
    uint32_t exitCode = 0;
    uint64_t elapsedMs = 0;
    bool circuitBreakerTripped = false;
    std::wstring extractedText;
};

struct IFilterWorkerLaunchOverride {
    std::wstring executablePath;
    std::wstring arguments;
    bool useRawArguments = false;
};

/// 进程级运行态查询：仅在 `Tools3000_Service.exe --ifilter-worker` 隔离短命子进程中返回 true。
/// 架构红线：主服务进程中始终返回 false，严禁主服务进程直接加载 query.dll / COM IFilter。
[[nodiscard]] bool isInsideIFilterWorkerProcess() noexcept;

/// 判定子进程退出码是否属于异常崩溃/中止（如 0xC0000409 / 0xC0000005 / CRT abort 退出码 3 等）
[[nodiscard]] bool isAbnormalIFilterWorkerExitCode(uint32_t exitCode) noexcept;

/// 在独立短命子进程（Job Object 内存+生命周期+UI 隔离 + 句柄白名单继承 + 令牌降权）中执行单次 COM IFilter 提取。
/// 若子进程发生非零崩溃退出或超硬超时，自动输出脱敏 spdlog::warn 并将文件登记进 SlowFileCircuitBreaker。
[[nodiscard]] OutOfProcessIFilterResult runOutOfProcessIFilterExtraction(
    void* hPinnedReadFile,
    const std::wstring& fileHintPath,
    std::wstring_view lowerExt,
    uint64_t fileSize,
    uint64_t lastWriteTime,
    const CancellationCheck& isCancelled = {},
    uint32_t timeoutMs = kDefaultIFilterWorkerTimeoutMs
);

/// `Tools3000_Service.exe --ifilter-worker` 短命子进程极简入口：
/// 不初始化主服务日志/单实例锁/SCM/MFT/DB/管道，单次 STA COM 初始化并完成提取后直接退出。
int runOutOfProcessIFilterWorkerEntry() noexcept;

/// 仅限自动化单元测试使用的受控 Worker 启动覆写 RAII 守卫
class ScopedIFilterWorkerLaunchOverrideForTest {
public:
    explicit ScopedIFilterWorkerLaunchOverrideForTest(IFilterWorkerLaunchOverride spec);
    ~ScopedIFilterWorkerLaunchOverrideForTest() noexcept;
    ScopedIFilterWorkerLaunchOverrideForTest(const ScopedIFilterWorkerLaunchOverrideForTest&) = delete;
    ScopedIFilterWorkerLaunchOverrideForTest& operator=(const ScopedIFilterWorkerLaunchOverrideForTest&) = delete;
};

}  // namespace tools3000::service::content

#endif  // TOOLS3000_SERVICE_CONTENT_OUTOFPROCESSIFILTERRUNNER_H
