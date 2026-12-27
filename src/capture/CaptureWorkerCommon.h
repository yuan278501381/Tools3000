#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureWorkerCommon.h — 重型媒体/AI 短命 Worker 子进程隔离公共原语 (SSOT)
//
// 职责:
//   1. 统一定义 Worker 模式标识、CLI 参数、管道/共享内存命名规则与超时常量
//   2. 提供零泄漏 ScopedHandle、可靠管道精确字节流读写与安全子进程拉起封装
//   3. 提供父进程死亡内核看门狗 (ParentProcessWatchdog)，配合宿主 Job Object 双重杜绝僵尸进程
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREWORKERCOMMON_H
#define TOOLS3000_CAPTURE_CAPTUREWORKERCOMMON_H

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <windows.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <cstdint>
#include <cstring>
#include <filesystem>
#include <functional>
#include <limits>
#include <string>
#include <string_view>
#include <thread>
#include <vector>

namespace tools3000::worker {

namespace Constants {
    inline constexpr const char* kWorkerEntryExportName = "Tools3000RunCaptureWorker";
    inline constexpr const wchar_t* kFlagWorkerMode     = L"--worker=";
    inline constexpr const wchar_t* kFlagPipeName       = L"--pipe=";
    inline constexpr const wchar_t* kFlagParentPid      = L"--parent-pid=";
    inline constexpr const wchar_t* kFlagIdleSeconds    = L"--idle-sec=";
    inline constexpr const wchar_t* kFlagIdleExplicit   = L"--idle-explicit=";
    inline constexpr const wchar_t* kFlagJobFile        = L"--job=";
    inline constexpr const wchar_t* kFlagCancelEvent    = L"--cancel-event=";
    inline constexpr const wchar_t* kFlagSafeCpuMode    = L"--safe-cpu=";
    inline constexpr const wchar_t* kFlagComputeBackend = L"--compute-backend=";

    inline constexpr const wchar_t* kModeOcr            = L"ocr";
    inline constexpr const wchar_t* kModeStudioExport   = L"studio-export";
    inline constexpr const wchar_t* kModeRecordEncode   = L"record-encode";
    inline constexpr const wchar_t* kModeMediaProbe     = L"media-probe";

    inline constexpr DWORD kPipeBufferBytes             = 256 * 1024;
    inline constexpr DWORD kPipeConnectTimeoutMs        = 15000;
    inline constexpr DWORD kWorkerGracefulExitWaitMs    = 4000;
    inline constexpr int   kLowRamOcrWorkerSoftTrimSeconds  = 45;   // 低内存(<16GB)或 RDP 阶段 1 软修剪周期 45s
    inline constexpr int   kDefaultOcrWorkerSoftTrimSeconds = 90;   // 阶段 1: >=16GB 物理机闲置 90s 执行软修剪 (DXGI Trim + 工作集收缩)，兼顾连续截图不换页与及时瘦身
    inline constexpr uint32_t kPostCompileOcrSoftTrimMs     = 2000; // 冷启首次编译 DirectML/WinML Session 完成后 2s 即时软修剪，立刻归还编译期 1GB+ 瞬态上传/暂存堆，同时保留全部已编译热桶
    inline constexpr int   kDefaultOcrWorkerIdleSeconds     = 300;  // 阶段 2: 16GB 级桌面机默认闲置 5 分钟优雅退出，及时归还 DirectML 独显与提交内存
    inline constexpr int   kHighRamOcrWorkerIdleSeconds     = 300;  // 阶段 2: 32GB+ 桌面机默认闲置 5 分钟优雅退出（告别 15 分钟死锁 1.4GB+ 独显）
    inline constexpr int   kAutoExitPolicyOcrIdleCapSeconds = 90;   // 「智能退场归零 (auto_exit)」内存策略下的 OCR Worker 退场封顶（90s 内 100% 释放显存与提交）
    inline constexpr int   kOpenCvCpuOcrWorkerIdleSeconds   = 30;   // OpenCV DNN CPU 后端：重载仅 ~225ms 但推理后内部特征图高占用，自动模式 30s 退场归零
    inline constexpr int   kLowRamOrRdpOcrWorkerIdleSeconds = 120;  // <=10GB 物理内存或远程桌面会话缩减至 120s
    inline constexpr int   kOcrWorkerIdleMinutesAuto            = -1;   // 自动适配硬件与内存策略（默认）
    inline constexpr int   kOcrWorkerIdleMinutesSessionResident = 0;    // 本次会话常驻（仅 Stage-1 软修剪，禁 Stage-2 闲置退出）
    inline constexpr int   kOcrWorkerIdleMinutesMin             = 1;    // 用户自定义闲置退出下限（1 分钟）
    inline constexpr int   kOcrWorkerIdleMinutesMax             = 1440; // 用户自定义闲置退出上限（1440 分钟 = 24 小时）
    inline constexpr int   kOcrWorkerMaxIdleSeconds             = kOcrWorkerIdleMinutesMax * 60;
    inline constexpr uint64_t kLowRamOcrIdleThresholdBytes  = 10ULL * 1024ULL * 1024ULL * 1024ULL;
    inline constexpr uint64_t kSoftTrimHighRamThresholdBytes = 14ULL * 1024ULL * 1024ULL * 1024ULL; // 16GB 物理机扣除硬件保留后约 15.x GiB
    inline constexpr uint64_t kHighRamOcrIdleThresholdBytes = 28ULL * 1024ULL * 1024ULL * 1024ULL; // 32GB 物理机扣除硬件保留后约 31.x GiB
    inline constexpr size_t kMaxDirectMlDetBuckets          = 2;    // DirectML GPU 检测画布桶保留 2 个 LRU 热桶，避免 960x640 与横屏 1280x1024 互踢抖动
    inline constexpr size_t kMaxDirectMlRecBuckets          = 4;    // DirectML GPU 识别微批桶最多保留 4 个全部甜点桶，彻底消除多尺寸截图驱逐重编
    inline constexpr uint32_t kMaxIpcStringBytes        = 16u * 1024u * 1024u;
} // namespace Constants

/// 根据硬件物理内存总量与远程桌面会话环境自适应解析 OCR Worker 闲置退场超时（显式测试覆盖优先）
[[nodiscard]] inline constexpr int resolveAdaptiveOcrWorkerIdleSeconds(
    uint64_t totalPhysMemoryBytes,
    bool isRemoteSession,
    int explicitOverrideSeconds = 0) noexcept {
    if (explicitOverrideSeconds > 0) {
        return explicitOverrideSeconds;
    }
    if (isRemoteSession ||
        (totalPhysMemoryBytes > 0 && totalPhysMemoryBytes <= Constants::kLowRamOcrIdleThresholdBytes)) {
        return Constants::kLowRamOrRdpOcrWorkerIdleSeconds;
    }
    if (totalPhysMemoryBytes >= Constants::kHighRamOcrIdleThresholdBytes) {
        return Constants::kHighRamOcrWorkerIdleSeconds;
    }
    return Constants::kDefaultOcrWorkerIdleSeconds;
}

/// 联动用户「内存策略 (gpuiMemoryPolicy)」收敛 OCR Worker 退场超时：
/// - "auto_exit"（智能退场归零）：封顶 90s（<=90s 硬件档保持原值），加速归还 DirectML 专用显存与虚拟提交；
/// - "warm_standby"（极速热待命）或未知值：采用硬件自适应基准（16GB/32GB+ 为 300s，低内存/RDP 为 120s）。
[[nodiscard]] inline constexpr int resolvePolicyAdjustedOcrWorkerIdleSeconds(
    int hardwareBaseIdleSec,
    std::string_view memoryPolicyId) noexcept {
    const int safeBase = (hardwareBaseIdleSec < 1) ? 1 : hardwareBaseIdleSec;
    if (memoryPolicyId == "auto_exit") {
        return (safeBase < Constants::kAutoExitPolicyOcrIdleCapSeconds)
            ? safeBase
            : Constants::kAutoExitPolicyOcrIdleCapSeconds;
    }
    return safeBase;
}

/// 规范化 OCR 计算后端偏好（SSOT）："auto" | "gpu" | "cpu"（未知或空值安全归一至 "auto"）
[[nodiscard]] inline std::string normalizeOcrComputeBackend(std::string_view raw) {
    size_t b = 0;
    while (b < raw.size() && (raw[b] == ' ' || raw[b] == '\t' || raw[b] == '\r' || raw[b] == '\n')) ++b;
    size_t e = raw.size();
    while (e > b && (raw[e - 1] == ' ' || raw[e - 1] == '\t' || raw[e - 1] == '\r' || raw[e - 1] == '\n')) --e;
    std::string lower;
    lower.reserve(e - b);
    for (size_t i = b; i < e; ++i) {
        const char ch = raw[i];
        lower.push_back((ch >= 'A' && ch <= 'Z') ? static_cast<char>(ch - 'A' + 'a') : ch);
    }
    if (lower == "gpu" || lower == "cpu" || lower == "auto") {
        return lower;
    }
    return "auto";
}

/// 严格校验用户传入的 OCR 计算后端枚举字面量是否合法（大小写不敏感："auto" | "gpu" | "cpu"）
[[nodiscard]] inline bool isValidOcrComputeBackendInput(std::string_view raw) {
    size_t b = 0;
    while (b < raw.size() && (raw[b] == ' ' || raw[b] == '\t' || raw[b] == '\r' || raw[b] == '\n')) ++b;
    size_t e = raw.size();
    while (e > b && (raw[e - 1] == ' ' || raw[e - 1] == '\t' || raw[e - 1] == '\r' || raw[e - 1] == '\n')) --e;
    std::string lower;
    lower.reserve(e - b);
    for (size_t i = b; i < e; ++i) {
        const char ch = raw[i];
        lower.push_back((ch >= 'A' && ch <= 'Z') ? static_cast<char>(ch - 'A' + 'a') : ch);
    }
    return lower == "auto" || lower == "gpu" || lower == "cpu";
}

/// 规范化用户自定义的 OCR 独立进程闲置退出分钟数（SSOT）：
/// - < 0 -> -1（自动适配硬件与内存策略）
/// - == 0 -> 0（本次会话常驻：保留 Stage-1 软修剪，禁用 Stage-2 闲置自退出）
/// - 1..1440 -> 原值（> 1440 自动钳位至 1440）
[[nodiscard]] inline constexpr int normalizeOcrWorkerIdleMinutes(int rawMinutes) noexcept {
    if (rawMinutes < 0) {
        return Constants::kOcrWorkerIdleMinutesAuto;
    }
    if (rawMinutes == 0) {
        return Constants::kOcrWorkerIdleMinutesSessionResident;
    }
    if (rawMinutes > Constants::kOcrWorkerIdleMinutesMax) {
        return Constants::kOcrWorkerIdleMinutesMax;
    }
    return rawMinutes;
}

/// 综合硬件自适应基准、全局内存策略 (gpuiMemoryPolicy) 与用户自定义 /ocr/workerIdleMinutes 解析实际生效的闲置退出秒数：
/// - userIdleMinutes == 0 -> 0（会话常驻，禁用 Stage-2 退出）
/// - userIdleMinutes >= 1 -> 规范化分钟数 * 60（用户显式自定义优先于默认自适应与 auto_exit 封顶）
/// - userIdleMinutes < 0 (-1 自动) -> 沿用硬件自适应 + 内存策略规则 (90s~300s)
[[nodiscard]] inline constexpr int resolveEffectiveOcrWorkerIdleSeconds(
    int hardwareBaseIdleSec,
    std::string_view memoryPolicyId,
    int userIdleMinutes) noexcept {
    const int normalizedMin = normalizeOcrWorkerIdleMinutes(userIdleMinutes);
    if (normalizedMin == Constants::kOcrWorkerIdleMinutesSessionResident) {
        return 0;
    }
    if (normalizedMin > 0) {
        return normalizedMin * 60;
    }
    return resolvePolicyAdjustedOcrWorkerIdleSeconds(hardwareBaseIdleSec, memoryPolicyId);
}

/// 根据 Worker 实际激活的深度推理后端动态收敛自动模式闲置退场周期：
/// - 若为会话常驻（baseIdleSec == 0）或用户显式设置了自定义分钟数（userExplicitIdle == true）：100% 尊重用户设定；
/// - 若实际运行在 OpenCV DNN CPU 回退后端（模型重载仅 ~225ms，而推理激活缓存占用高）：自动模式封顶收敛至 30s 及时退场归零；
/// - WinML DirectML GPU / WinML CPU 保持原有热保活周期，确保 0ms 热启。
[[nodiscard]] inline constexpr int resolveBackendAdjustedOcrWorkerIdleSeconds(
    int baseIdleSec,
    bool userExplicitIdle,
    std::string_view activeBackend) noexcept {
    if (baseIdleSec == 0 || userExplicitIdle) {
        return baseIdleSec;
    }
    const int safeBase = (baseIdleSec < 1) ? 1 : baseIdleSec;
    if (activeBackend == "opencv_dnn_cpu") {
        return (safeBase < Constants::kOpenCvCpuOcrWorkerIdleSeconds)
            ? safeBase
            : Constants::kOpenCvCpuOcrWorkerIdleSeconds;
    }
    return safeBase;
}

/// 根据硬件物理内存总量与远程桌面会话环境自适应解析阶段 1 软修剪延迟（>=16GB 机器 90s）
[[nodiscard]] inline constexpr int resolveAdaptiveOcrWorkerSoftTrimSeconds(
    uint64_t totalPhysMemoryBytes,
    bool isRemoteSession) noexcept {
    if (isRemoteSession ||
        (totalPhysMemoryBytes > 0 && totalPhysMemoryBytes < Constants::kSoftTrimHighRamThresholdBytes)) {
        return Constants::kLowRamOcrWorkerSoftTrimSeconds;
    }
    return Constants::kDefaultOcrWorkerSoftTrimSeconds;
}

struct OcrWorkerIdleSchedule {
    bool enableSoftTrim = false;
    int stage1Seconds = 0;
    int stage2Seconds = 0;
    bool disableIdleExit = false;
};

/// 计算 OCR Worker 两阶段保活/退场时间表：
/// - 当 idleSeconds == 0（本次会话常驻）：严格启用 Stage-1 软修剪（DXGI Trim + 工作集收缩），禁用 Stage-2 闲置退出
/// - 当 idleSeconds > 0 且 <= 软修剪阈值（或软修剪 >= 120s 且总超时 <= 120s）：跳过软修剪并在 idleSeconds 到期时优雅退场
/// - 否则在 softTrimSeconds 执行阶段 1 软修剪，并在累计达到 idleSeconds 时执行阶段 2 彻底退场
[[nodiscard]] inline constexpr OcrWorkerIdleSchedule computeOcrWorkerIdleSchedule(
    int idleSeconds,
    int softTrimSeconds = Constants::kDefaultOcrWorkerSoftTrimSeconds) noexcept {
    if (idleSeconds == 0) {
        const int safeSoft = (softTrimSeconds > 0)
            ? softTrimSeconds
            : Constants::kDefaultOcrWorkerSoftTrimSeconds;
        return OcrWorkerIdleSchedule{true, safeSoft, 0, true};
    }
    const int safeIdle = (idleSeconds < 1) ? 1 : idleSeconds;
    const bool enableSoft = (softTrimSeconds > 0) &&
                            (safeIdle > softTrimSeconds) &&
                            !(safeIdle <= Constants::kLowRamOrRdpOcrWorkerIdleSeconds &&
                              softTrimSeconds >= Constants::kLowRamOrRdpOcrWorkerIdleSeconds);
    if (enableSoft) {
        return OcrWorkerIdleSchedule{true, softTrimSeconds, safeIdle - softTrimSeconds, false};
    }
    return OcrWorkerIdleSchedule{false, safeIdle, 0, false};
}

/// 从 DirectML 识别桶 LRU 访问时间戳表中挑选需要淘汰的最久未使用活跃槽位；
/// 若当前活跃桶数未达到上限 maxActiveBuckets，返回 N（表示无需淘汰）。
template <size_t N>
[[nodiscard]] inline size_t selectDirectMlLruEvictionSlot(
    const std::array<bool, N>& activeMask,
    const std::array<uint64_t, N>& lastUsedTicks,
    size_t targetSlot,
    size_t maxActiveBuckets = Constants::kMaxDirectMlRecBuckets) noexcept {
    if (targetSlot >= N || activeMask[targetSlot] || maxActiveBuckets == 0) {
        return N;
    }
    size_t activeCount = 0;
    size_t victimSlot = N;
    uint64_t oldestTick = (std::numeric_limits<uint64_t>::max)();
    for (size_t i = 0; i < N; ++i) {
        if (!activeMask[i]) continue;
        ++activeCount;
        if (i == targetSlot) continue;
        if (victimSlot == N || lastUsedTicks[i] < oldestTick) {
            oldestTick = lastUsedTicks[i];
            victimSlot = i;
        }
    }
    if (activeCount < maxActiveBuckets) {
        return N;
    }
    return victimSlot;
}

class ScopedHandle {
public:
    ScopedHandle() noexcept = default;
    explicit ScopedHandle(HANDLE handle) noexcept : m_handle(normalize(handle)) {}
    ~ScopedHandle() noexcept { reset(); }

    ScopedHandle(const ScopedHandle&) = delete;
    ScopedHandle& operator=(const ScopedHandle&) = delete;

    ScopedHandle(ScopedHandle&& other) noexcept : m_handle(other.release()) {}
    ScopedHandle& operator=(ScopedHandle&& other) noexcept {
        if (this != &other) {
            reset(other.release());
        }
        return *this;
    }

    HANDLE get() const noexcept { return m_handle; }
    explicit operator bool() const noexcept { return m_handle != nullptr; }

    HANDLE release() noexcept {
        HANDLE h = m_handle;
        m_handle = nullptr;
        return h;
    }

    void reset(HANDLE handle = nullptr) noexcept {
        if (m_handle != nullptr) {
            CloseHandle(m_handle);
        }
        m_handle = normalize(handle);
    }

private:
    static HANDLE normalize(HANDLE h) noexcept {
        return (h == INVALID_HANDLE_VALUE) ? nullptr : h;
    }
    HANDLE m_handle = nullptr;
};

class ScopedMapView {
public:
    ScopedMapView() noexcept = default;
    explicit ScopedMapView(void* ptr) noexcept : m_ptr(ptr) {}
    ~ScopedMapView() noexcept { reset(); }

    ScopedMapView(const ScopedMapView&) = delete;
    ScopedMapView& operator=(const ScopedMapView&) = delete;

    ScopedMapView(ScopedMapView&& other) noexcept : m_ptr(other.m_ptr) {
        other.m_ptr = nullptr;
    }
    ScopedMapView& operator=(ScopedMapView&& other) noexcept {
        if (this != &other) {
            reset();
            m_ptr = other.m_ptr;
            other.m_ptr = nullptr;
        }
        return *this;
    }

    void* get() const noexcept { return m_ptr; }
    uint8_t* bytes() const noexcept { return static_cast<uint8_t*>(m_ptr); }
    explicit operator bool() const noexcept { return m_ptr != nullptr; }

    void reset(void* ptr = nullptr) noexcept {
        if (m_ptr != nullptr) {
            UnmapViewOfFile(m_ptr);
        }
        m_ptr = ptr;
    }

private:
    void* m_ptr = nullptr;
};

inline std::atomic<bool>& runningInsideWorkerFlag() noexcept {
    static std::atomic<bool> s_inWorker{false};
    return s_inWorker;
}

inline bool isRunningInsideWorkerProcess() noexcept {
    return runningInsideWorkerFlag().load(std::memory_order_acquire);
}

inline void markRunningInsideWorkerProcess() noexcept {
    runningInsideWorkerFlag().store(true, std::memory_order_release);
}

inline std::wstring makeUniqueSessionSuffix() {
    static std::atomic<uint64_t> s_seq{1};
    const DWORD pid = GetCurrentProcessId();
    const uint64_t tick = GetTickCount64();
    const uint64_t seq = s_seq.fetch_add(1, std::memory_order_relaxed);
    return std::to_wstring(pid) + L"_" + std::to_wstring(tick) + L"_" + std::to_wstring(seq);
}

inline std::wstring makeLocalPipeName(std::wstring_view tag) {
    std::wstring name = L"\\\\.\\pipe\\Tools3000_";
    name.append(tag);
    name.push_back(L'_');
    name.append(makeUniqueSessionSuffix());
    return name;
}

inline std::wstring makeLocalObjectName(std::wstring_view tag) {
    std::wstring name = L"Local\\Tools3000_";
    name.append(tag);
    name.push_back(L'_');
    name.append(makeUniqueSessionSuffix());
    return name;
}

inline bool envFlagEnabled(const wchar_t* name) noexcept {
    wchar_t buf[16]{};
    const DWORD len = GetEnvironmentVariableW(name, buf, static_cast<DWORD>(std::size(buf)));
    return len > 0 && (buf[0] == L'1' || buf[0] == L't' || buf[0] == L'T' || buf[0] == L'y' || buf[0] == L'Y');
}

inline std::wstring toLowerWideAscii(std::wstring s) {
    for (wchar_t& ch : s) {
        if (ch >= L'A' && ch <= L'Z') {
            ch = static_cast<wchar_t>(ch - L'A' + L'a');
        }
    }
    return s;
}

/// 定位宿主 Tools3000.exe 路径：
/// - 生产环境运行于 Tools3000.exe 内部时直接返回自身路径
/// - 单测环境 (Tools3000Tests.exe) 默认返回空路径（保持进程内快跑），显式注入 overrideExe 时使用指定路径
inline std::filesystem::path resolveHostWorkerExecutablePath(
    const std::filesystem::path& overrideExe = {}) {
    std::error_code ec;
    if (!overrideExe.empty()) {
        if (std::filesystem::is_regular_file(overrideExe, ec) && !ec) {
            return overrideExe;
        }
        return {};
    }
    wchar_t modulePath[MAX_PATH * 4]{};
    const DWORD len = GetModuleFileNameW(nullptr, modulePath, static_cast<DWORD>(std::size(modulePath)));
    if (len == 0 || len >= std::size(modulePath)) {
        return {};
    }
    const std::filesystem::path selfPath(modulePath);
    if (toLowerWideAscii(selfPath.filename().wstring()) == L"tools3000.exe") {
        return selfPath;
    }
    return {};
}

inline std::wstring quoteWindowsArg(std::wstring_view arg) {
    std::wstring out;
    out.reserve(arg.size() + 2);
    out.push_back(L'"');
    size_t backslashes = 0;
    for (wchar_t ch : arg) {
        if (ch == L'\\') {
            ++backslashes;
        } else if (ch == L'"') {
            out.append(backslashes * 2 + 1, L'\\');
            out.push_back(L'"');
            backslashes = 0;
        } else {
            if (backslashes > 0) {
                out.append(backslashes, L'\\');
                backslashes = 0;
            }
            out.push_back(ch);
        }
    }
    if (backslashes > 0) {
        out.append(backslashes * 2, L'\\');
    }
    out.push_back(L'"');
    return out;
}

inline bool launchHiddenWorkerProcess(
    const std::filesystem::path& exePath,
    const std::vector<std::wstring>& args,
    ScopedHandle& outProcessHandle,
    DWORD* outPid = nullptr,
    DWORD priorityClass = NORMAL_PRIORITY_CLASS) {
    outProcessHandle.reset();
    if (outPid) *outPid = 0;
    if (exePath.empty()) return false;

    std::wstring cmdLine = quoteWindowsArg(exePath.wstring());
    for (const auto& arg : args) {
        cmdLine.push_back(L' ');
        cmdLine.append(quoteWindowsArg(arg));
    }

    // 前台交互型 --worker=ocr 子进程自动提升至 ABOVE_NORMAL_PRIORITY_CLASS，
    // 确保前台识图在后台扫描/编译等高负载场景下依然获得优先调度
    DWORD effectivePriority = priorityClass;
    if (effectivePriority == NORMAL_PRIORITY_CLASS) {
        const std::wstring ocrModeFlag = std::wstring(Constants::kFlagWorkerMode) + Constants::kModeOcr;
        for (const auto& arg : args) {
            if (arg == ocrModeFlag) {
                effectivePriority = ABOVE_NORMAL_PRIORITY_CLASS;
                break;
            }
        }
    }

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;

    PROCESS_INFORMATION pi{};
    const std::wstring exeWide = exePath.wstring();
    const std::wstring workDir = exePath.parent_path().wstring();
    std::vector<wchar_t> mutableCmd(cmdLine.begin(), cmdLine.end());
    mutableCmd.push_back(L'\0');

    const BOOL ok = CreateProcessW(
        exeWide.c_str(),
        mutableCmd.data(),
        nullptr,
        nullptr,
        FALSE,
        CREATE_NO_WINDOW | effectivePriority,
        nullptr,
        workDir.empty() ? nullptr : workDir.c_str(),
        &si,
        &pi);
    if (!ok) {
        return false;
    }
    CloseHandle(pi.hThread);
    outProcessHandle.reset(pi.hProcess);
    if (outPid) *outPid = pi.dwProcessId;
    return true;
}

/// 带超时与子进程存活监测的异步命名管道服务端连接等待
inline bool waitForPipeClientWithTimeout(
    HANDLE pipeServer,
    HANDLE childProcess,
    DWORD timeoutMs) {
    if (!pipeServer || pipeServer == INVALID_HANDLE_VALUE) return false;
    ScopedHandle evt(CreateEventW(nullptr, TRUE, FALSE, nullptr));
    if (!evt) return false;

    OVERLAPPED ov{};
    ov.hEvent = evt.get();
    const BOOL immediate = ConnectNamedPipe(pipeServer, &ov);
    if (immediate) {
        return true;
    }
    const DWORD err = GetLastError();
    if (err == ERROR_PIPE_CONNECTED) {
        return true;
    }
    if (err != ERROR_IO_PENDING) {
        return false;
    }

    HANDLE waitHandles[2] = {evt.get(), childProcess};
    const DWORD count = (childProcess != nullptr) ? 2u : 1u;
    const DWORD waitRes = WaitForMultipleObjects(count, waitHandles, FALSE, timeoutMs);
    if (waitRes == WAIT_OBJECT_0) {
        DWORD transferred = 0;
        return GetOverlappedResult(pipeServer, &ov, &transferred, FALSE) != FALSE;
    }
    CancelIoEx(pipeServer, &ov);
    DWORD cancelTransferred = 0;
    (void)GetOverlappedResult(pipeServer, &ov, &cancelTransferred, TRUE);
    return false;
}

/// 命名管道客户端带退避重试连接
inline ScopedHandle connectPipeClientWithRetry(const std::wstring& pipeName, DWORD timeoutMs) {
    const uint64_t deadline = GetTickCount64() + timeoutMs;
    while (true) {
        HANDLE h = CreateFileW(
            pipeName.c_str(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            nullptr,
            OPEN_EXISTING,
            0,
            nullptr);
        if (h != INVALID_HANDLE_VALUE) {
            return ScopedHandle(h);
        }
        const DWORD err = GetLastError();
        if (GetTickCount64() >= deadline) {
            return {};
        }
        if (err == ERROR_PIPE_BUSY) {
            WaitNamedPipeW(pipeName.c_str(), 100);
        } else if (err == ERROR_FILE_NOT_FOUND) {
            Sleep(10);
        } else {
            return {};
        }
    }
}

/// 同步管道精确写满全部字节（管道须为阻塞模式，或通过局部 OVERLAPPED 兼容 FILE_FLAG_OVERLAPPED）
inline bool writeExact(HANDLE handle, const void* data, size_t size, bool overlappedHandle = false) {
    if (!handle || handle == INVALID_HANDLE_VALUE) return false;
    const auto* ptr = static_cast<const uint8_t*>(data);
    size_t remaining = size;
    ScopedHandle evt;
    if (overlappedHandle) {
        evt.reset(CreateEventW(nullptr, TRUE, FALSE, nullptr));
        if (!evt) return false;
    }
    while (remaining > 0) {
        const DWORD chunk = static_cast<DWORD>((std::min<size_t>)(remaining, 64ULL * 1024ULL * 1024ULL));
        DWORD written = 0;
        if (overlappedHandle) {
            ResetEvent(evt.get());
            OVERLAPPED ov{};
            ov.hEvent = evt.get();
            if (!WriteFile(handle, ptr, chunk, &written, &ov)) {
                if (GetLastError() != ERROR_IO_PENDING) return false;
                if (!GetOverlappedResult(handle, &ov, &written, TRUE)) return false;
            }
        } else {
            if (!WriteFile(handle, ptr, chunk, &written, nullptr)) {
                return false;
            }
        }
        if (written == 0) return false;
        ptr += written;
        remaining -= written;
    }
    return true;
}

/// 命名管道读取结果枚举（支持精确区分空窗超时与管道断开/父进程退出，支撑两阶段保活）
enum class PipeReadStatus {
    Ok = 0,
    Timeout,
    Aborted,
    ErrorOrEof,
};

/// 同步管道精确读满全部字节并返回精细状态（仅 overlappedHandle=true 时支持超时与外部中断事件）
inline PipeReadStatus readExactWithStatus(
    HANDLE handle,
    void* data,
    size_t size,
    bool overlappedHandle = false,
    DWORD timeoutMs = INFINITE,
    HANDLE abortEvent = nullptr) {
    if (!handle || handle == INVALID_HANDLE_VALUE) return PipeReadStatus::ErrorOrEof;
    auto* ptr = static_cast<uint8_t*>(data);
    size_t remaining = size;
    ScopedHandle evt;
    if (overlappedHandle) {
        evt.reset(CreateEventW(nullptr, TRUE, FALSE, nullptr));
        if (!evt) return PipeReadStatus::ErrorOrEof;
    }
    const uint64_t deadline = (timeoutMs == INFINITE) ? 0ULL : (GetTickCount64() + timeoutMs);
    while (remaining > 0) {
        const DWORD chunk = static_cast<DWORD>((std::min<size_t>)(remaining, 64ULL * 1024ULL * 1024ULL));
        DWORD got = 0;
        if (overlappedHandle) {
            ResetEvent(evt.get());
            OVERLAPPED ov{};
            ov.hEvent = evt.get();
            if (!ReadFile(handle, ptr, chunk, &got, &ov)) {
                const DWORD err = GetLastError();
                if (err != ERROR_IO_PENDING) return PipeReadStatus::ErrorOrEof;
                DWORD waitMs = INFINITE;
                if (timeoutMs != INFINITE) {
                    const uint64_t now = GetTickCount64();
                    if (now >= deadline) {
                        CancelIoEx(handle, &ov);
                        DWORD cancelledGot = 0;
                        const BOOL completed = GetOverlappedResult(handle, &ov, &cancelledGot, TRUE);
                        if (completed && cancelledGot > 0) {
                            ptr += cancelledGot;
                            remaining -= cancelledGot;
                            continue;
                        }
                        return (remaining == size) ? PipeReadStatus::Timeout : PipeReadStatus::ErrorOrEof;
                    }
                    waitMs = static_cast<DWORD>(deadline - now);
                }
                HANDLE waitHandles[2] = {evt.get(), abortEvent};
                const DWORD count = (abortEvent != nullptr) ? 2u : 1u;
                const DWORD waitRes = WaitForMultipleObjects(count, waitHandles, FALSE, waitMs);
                if (waitRes != WAIT_OBJECT_0) {
                    CancelIoEx(handle, &ov);
                    // 严格同步等待内核取消落地，防止栈上 OVERLAPPED 析构悬空；
                    // 若临界微秒数据恰已抵达，则平滑续读避免丢包错位
                    DWORD cancelledGot = 0;
                    const BOOL completed = GetOverlappedResult(handle, &ov, &cancelledGot, TRUE);
                    if (waitRes == WAIT_TIMEOUT) {
                        if (completed && cancelledGot > 0) {
                            ptr += cancelledGot;
                            remaining -= cancelledGot;
                            continue;
                        }
                        return (remaining == size) ? PipeReadStatus::Timeout : PipeReadStatus::ErrorOrEof;
                    }
                    if (waitRes == WAIT_OBJECT_0 + 1) {
                        return PipeReadStatus::Aborted;
                    }
                    return PipeReadStatus::ErrorOrEof;
                }
                if (!GetOverlappedResult(handle, &ov, &got, FALSE)) return PipeReadStatus::ErrorOrEof;
            }
        } else {
            if (!ReadFile(handle, ptr, chunk, &got, nullptr)) {
                return PipeReadStatus::ErrorOrEof;
            }
        }
        if (got == 0) return PipeReadStatus::ErrorOrEof;
        ptr += got;
        remaining -= got;
    }
    return PipeReadStatus::Ok;
}

/// 同步管道精确读满全部字节（支持可选读取超时与外部中断事件，仅 overlappedHandle=true 时生效）
inline bool readExact(
    HANDLE handle,
    void* data,
    size_t size,
    bool overlappedHandle = false,
    DWORD timeoutMs = INFINITE,
    HANDLE abortEvent = nullptr) {
    return readExactWithStatus(handle, data, size, overlappedHandle, timeoutMs, abortEvent) == PipeReadStatus::Ok;
}

template <typename T>
inline bool writePod(HANDLE handle, const T& value, bool overlappedHandle = false) {
    static_assert(std::is_trivially_copyable_v<T>);
    return writeExact(handle, &value, sizeof(T), overlappedHandle);
}

template <typename T>
inline PipeReadStatus readPodWithStatus(
    HANDLE handle,
    T& value,
    bool overlappedHandle = false,
    DWORD timeoutMs = INFINITE,
    HANDLE abortEvent = nullptr) {
    static_assert(std::is_trivially_copyable_v<T>);
    return readExactWithStatus(handle, &value, sizeof(T), overlappedHandle, timeoutMs, abortEvent);
}

template <typename T>
inline bool readPod(
    HANDLE handle,
    T& value,
    bool overlappedHandle = false,
    DWORD timeoutMs = INFINITE,
    HANDLE abortEvent = nullptr) {
    static_assert(std::is_trivially_copyable_v<T>);
    return readExact(handle, &value, sizeof(T), overlappedHandle, timeoutMs, abortEvent);
}

inline bool writeString(HANDLE handle, std::string_view text, bool overlappedHandle = false) {
    if (text.size() > Constants::kMaxIpcStringBytes) return false;
    const uint32_t len = static_cast<uint32_t>(text.size());
    if (!writePod(handle, len, overlappedHandle)) return false;
    return len == 0 || writeExact(handle, text.data(), len, overlappedHandle);
}

inline bool readString(
    HANDLE handle,
    std::string& out,
    bool overlappedHandle = false,
    DWORD timeoutMs = INFINITE,
    HANDLE abortEvent = nullptr) {
    uint32_t len = 0;
    if (!readPod(handle, len, overlappedHandle, timeoutMs, abortEvent)) return false;
    if (len > Constants::kMaxIpcStringBytes) return false;
    out.resize(len);
    return len == 0 || readExact(handle, out.data(), len, overlappedHandle, timeoutMs, abortEvent);
}

/// 解析命令行 --key=value 参数值
inline std::wstring findCliOptionValue(int argc, const wchar_t* const* argv, std::wstring_view prefix) {
    for (int i = 0; i < argc; ++i) {
        if (!argv[i]) continue;
        const std::wstring_view arg(argv[i]);
        if (arg.size() >= prefix.size() && arg.compare(0, prefix.size(), prefix) == 0) {
            return std::wstring(arg.substr(prefix.size()));
        }
    }
    return {};
}

/// 子进程父进程死亡看门狗：主进程一旦退出或崩溃，立即触发回调并在短宽限后强制退出自身，零僵尸残留
class ParentProcessWatchdog {
public:
    ParentProcessWatchdog(DWORD parentPid, std::function<void()> onParentDied = nullptr) {
        if (parentPid == 0) return;
        m_parent.reset(OpenProcess(SYNCHRONIZE, FALSE, parentPid));
        m_stopEvent.reset(CreateEventW(nullptr, TRUE, FALSE, nullptr));
        if (!m_parent || !m_stopEvent) return;
        m_thread = std::thread([this, cb = std::move(onParentDied)]() {
            HANDLE handles[2] = {m_stopEvent.get(), m_parent.get()};
            const DWORD res = WaitForMultipleObjects(2, handles, FALSE, INFINITE);
            if (res == WAIT_OBJECT_0 + 1) {
                if (cb) {
                    try { cb(); } catch (...) {}
                }
                if (WaitForSingleObject(m_stopEvent.get(), 400) == WAIT_TIMEOUT) {
                    TerminateProcess(GetCurrentProcess(), 0);
                }
            }
        });
    }

    ~ParentProcessWatchdog() {
        stop();
    }

    ParentProcessWatchdog(const ParentProcessWatchdog&) = delete;
    ParentProcessWatchdog& operator=(const ParentProcessWatchdog&) = delete;

    void stop() noexcept {
        if (m_stopEvent) {
            SetEvent(m_stopEvent.get());
        }
        if (m_thread.joinable()) {
            m_thread.join();
        }
        m_parent.reset();
        m_stopEvent.reset();
    }

private:
    ScopedHandle m_parent;
    ScopedHandle m_stopEvent;
    std::thread m_thread;
};

} // namespace tools3000::worker

#endif // TOOLS3000_CAPTURE_CAPTUREWORKERCOMMON_H
