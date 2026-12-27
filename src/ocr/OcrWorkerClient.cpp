// ─────────────────────────────────────────────────────────────────────────────
// OcrWorkerClient.cpp — 宿主侧独立短命 OCR Worker 进程客户端实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#include "ocr/OcrWorkerClient.h"
#include "ocr/OcrWorkerProtocol.h"
#include "ocr/OcrProbeCache.h"
#include "core/config/ConfigManager.h"
#include "core/logger/Logger.h"
#include "core/utils/TraceId.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/WinUtils.h"

#include <chrono>
#include <cstring>

namespace tools3000::ocr {

namespace {

constexpr DWORD kOcrStageTimeoutMs = OcrComputePolicyConstants::kOcrStageTimeoutMs;
constexpr DWORD kOcrColdStartTimeoutMs = OcrComputePolicyConstants::kOcrColdStartTimeoutMs;
constexpr int64_t kSafeCpuCooldownSeconds = OcrComputePolicyConstants::kSafeCpuCooldownSeconds;
constexpr int kConsecutiveTimeoutsForSafeMode = OcrComputePolicyConstants::kConsecutiveTimeoutsForSafeMode;

bool isLikelyRealCrashExitCode(DWORD exitCode) noexcept {
    if (exitCode == STILL_ACTIVE || exitCode == 0u) {
        return false;
    }
    return true;
}

std::string readConfiguredComputeBackend() {
    try {
        return worker::normalizeOcrComputeBackend(
            tools3000::core::ConfigManager::instance().get<std::string>("/ocr/computeBackend", "auto"));
    } catch (...) {
        return "auto";
    }
}

int readConfiguredWorkerIdleMinutes() {
    try {
        return worker::normalizeOcrWorkerIdleMinutes(
            tools3000::core::ConfigManager::instance().get<int>(
                "/ocr/workerIdleMinutes", worker::Constants::kOcrWorkerIdleMinutesAuto));
    } catch (...) {
        return worker::Constants::kOcrWorkerIdleMinutesAuto;
    }
}

} // namespace

void formatOcrStageFeedback(
    OcrRecognitionStage stage,
    uint32_t count,
    const std::string& detail,
    bool isZh,
    std::wstring& outMessage,
    std::wstring& outBadge) {
    outMessage.clear();
    outBadge.clear();

    auto scriptLabel = [&](const std::string& script) -> std::wstring {
        if (script == "korean")   return isZh ? L"韩语" : L"Korean";
        if (script == "cyrillic") return isZh ? L"俄语/西里尔文" : L"Cyrillic";
        if (script == "arabic")   return isZh ? L"阿拉伯语" : L"Arabic";
        if (script == "thai")     return isZh ? L"泰语" : L"Thai";
        if (script == "japan")    return isZh ? L"日语" : L"Japanese";
        if (script == "latin")    return isZh ? L"拉丁扩展" : L"Latin";
        return isZh ? L"扩展语种" : L"Extended Script";
    };

    switch (stage) {
        case OcrRecognitionStage::DeepModelLoading:
            outMessage = isZh
                ? L"正在启动离线深度识别引擎，请稍候..."
                : L"Loading offline deep OCR engine...";
            outBadge = isZh ? L"离线引擎启动中" : L"Loading Engine";
            break;
        case OcrRecognitionStage::DeepCpuInference:
            if (count > 0) {
                outMessage = isZh
                    ? (L"深度离线识别中（CPU 兼容模式 · " + std::to_wstring(count) + L" 行文字）...")
                    : (L"Deep offline OCR in progress (CPU mode · " + std::to_wstring(count) + L" lines)...");
            } else {
                outMessage = isZh
                    ? L"已进入深度离线识别（CPU 兼容模式），正在分析画面..."
                    : L"Running deep offline OCR (CPU compatible mode)...";
            }
            outBadge = isZh ? L"CPU 深度模式" : L"CPU Deep Mode";
            break;
        case OcrRecognitionStage::DeepMultiLineRecognizing:
            if (count > 0) {
                outMessage = isZh
                    ? (L"高精度深度模型正在识别 " + std::to_wstring(count) + L" 行文字...")
                    : (L"High-precision deep model recognizing " + std::to_wstring(count) + L" lines...");
            } else {
                outMessage = isZh
                    ? L"已进入高精度深度识别模型，正在精细解析文字..."
                    : L"Running high-precision deep OCR model...";
            }
            outBadge = (detail == "server")
                ? (isZh ? L"高精度深度模式" : L"High-Precision Mode")
                : (isZh ? L"深度识别中" : L"Deep OCR");
            break;
        case OcrRecognitionStage::LowConfidenceRefining:
            outMessage = isZh
                ? (L"检测到 " + std::to_wstring(count) + L" 处疑难文字，正在高精度精修...")
                : (L"Refining " + std::to_wstring(count) + L" challenging text lines...");
            outBadge = isZh ? L"高精度精修中" : L"Refining";
            break;
        case OcrRecognitionStage::AutoScriptSwitching: {
            const std::wstring langW = scriptLabel(detail);
            outMessage = isZh
                ? (L"检测到 " + langW + L"，正在使用扩展语种模型复核...")
                : (L"Detected " + langW + L", re-recognizing with script pack...");
            outBadge = langW;
            break;
        }
        default:
            break;
    }
}

OcrWorkerClient& OcrWorkerClient::instance() {
    static OcrWorkerClient inst;
    return inst;
}

OcrWorkerClient::~OcrWorkerClient() {
    shutdownWorker();
}

int64_t OcrWorkerClient::currentUnixSeconds() noexcept {
    return std::chrono::duration_cast<std::chrono::seconds>(
        std::chrono::system_clock::now().time_since_epoch()).count();
}

void OcrWorkerClient::engageSafeCpuCooldown(const char* reason) noexcept {
    const int64_t untilSec = currentUnixSeconds() + kSafeCpuCooldownSeconds;
    m_safeCpuUntilUnixSec.store(untilSec, std::memory_order_release);
    try {
        LOG_WARN("OcrWorkerClient: engaged self-healing CPU safe mode for {}s (reason={})",
                 kSafeCpuCooldownSeconds, reason ? reason : "unknown");
    } catch (...) {
    }
}

void OcrWorkerClient::setTestOverride(
    bool enabled,
    const std::filesystem::path& workerExePath,
    int idleSecondsOverride) {
    shutdownWorker();
    m_safeCpuUntilUnixSec.store(0, std::memory_order_release);
    m_consecutiveTimeouts.store(0, std::memory_order_release);
    std::lock_guard<std::mutex> lock(m_configMutex);
    m_testOverrideSet = true;
    m_testOverrideEnabled = enabled;
    m_testWorkerExePath = workerExePath;
    m_idleSecondsOverride = idleSecondsOverride;
}

bool OcrWorkerClient::isSafeCpuModeLatched() const noexcept {
    return safeCpuCooldownRemainingSeconds() > 0;
}

int OcrWorkerClient::safeCpuCooldownRemainingSeconds() const noexcept {
    const int64_t untilSec = m_safeCpuUntilUnixSec.load(std::memory_order_acquire);
    if (untilSec <= 0) {
        return 0;
    }
    const int64_t nowSec = currentUnixSeconds();
    if (nowSec >= untilSec) {
        return 0;
    }
    return static_cast<int>(untilSec - nowSec);
}

void OcrWorkerClient::resetSafeCpuMode() noexcept {
    m_safeCpuUntilUnixSec.store(0, std::memory_order_release);
    m_consecutiveTimeouts.store(0, std::memory_order_release);
    OcrProbeCache::invalidate();
    try {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_pipe || m_childProcess) {
            closeWorkerLocked(/*sendShutdownCmd=*/true);
        }
    } catch (...) {
    }
}

bool OcrWorkerClient::isGpuDemotedByProbeCache() const noexcept {
    return OcrProbeCache::isPreferCpuCached();
}

void OcrWorkerClient::applyComputeOrIdleSettingsChange(
    bool computeBackendChanged,
    std::string_view newComputeBackend,
    bool workerIdleMinutesChanged) {
    if (!computeBackendChanged && !workerIdleMinutesChanged) {
        return;
    }
    if (computeBackendChanged && worker::normalizeOcrComputeBackend(newComputeBackend) == "gpu") {
        OcrProbeCache::invalidate();
        resetSafeCpuMode();
        DeepOcrEngine::instance().resetGpuRuntimeBlacklist();
    }
    shutdownWorker();
    if (computeBackendChanged) {
        DeepOcrEngine::instance().releaseLoadedModels();
    }
}

void OcrWorkerClient::resetSafeCpuModeForTest() noexcept {
    resetSafeCpuMode();
}

bool OcrWorkerClient::isOutOfProcessAvailable() const {
    if (worker::isRunningInsideWorkerProcess()) {
        return false;
    }
    if (worker::envFlagEnabled(L"TOOLS3000_OCR_INPROC")) {
        return false;
    }
    std::filesystem::path overrideExe;
    {
        std::lock_guard<std::mutex> lock(m_configMutex);
        if (m_testOverrideSet) {
            if (!m_testOverrideEnabled) return false;
            overrideExe = m_testWorkerExePath;
        }
    }
    return !worker::resolveHostWorkerExecutablePath(overrideExe).empty();
}

bool OcrWorkerClient::isChildAliveLocked() const noexcept {
    if (!m_childProcess) return false;
    return WaitForSingleObject(m_childProcess.get(), 0) == WAIT_TIMEOUT;
}

bool OcrWorkerClient::isWorkerRunning() const {
    std::lock_guard<std::mutex> lock(m_mutex);
    return isChildAliveLocked();
}

DWORD OcrWorkerClient::activeWorkerPid() const noexcept {
    return m_childPid.load(std::memory_order_acquire);
}

void OcrWorkerClient::closeWorkerLocked(bool sendShutdownCmd) {
    if (m_pipe) {
        if (sendShutdownCmd && isChildAliveLocked()) {
            worker_proto::RequestHeader req{};
            req.command = static_cast<uint32_t>(worker_proto::Command::Shutdown);
            worker::writePod(m_pipe.get(), req, /*overlapped=*/true);
            FlushFileBuffers(m_pipe.get());
        }
        DisconnectNamedPipe(m_pipe.get());
        m_pipe.reset();
    }
    if (m_childProcess) {
        if (WaitForSingleObject(m_childProcess.get(), worker::Constants::kWorkerGracefulExitWaitMs) == WAIT_TIMEOUT) {
            TerminateProcess(m_childProcess.get(), 0);
            WaitForSingleObject(m_childProcess.get(), 1000);
        }
        m_childProcess.reset();
    }
    m_childPid.store(0, std::memory_order_release);
    m_workerTier.clear();
    m_workerModelDir.clear();
    m_workerComputeBackend.clear();
    m_workerIdleSec = -1;
    m_workerUserExplicitIdle = false;
    m_workerSafeCpuMode = false;
}

void OcrWorkerClient::shutdownWorker() {
    {
        std::lock_guard<std::mutex> pLock(m_prewarmMutex);
        m_prewarmThread.requestStop();
    }
    m_prewarmThread.join();
    std::lock_guard<std::mutex> lock(m_mutex);
    closeWorkerLocked(/*sendShutdownCmd=*/true);
}

void OcrWorkerClient::prewarmAsync() {
    if (!isOutOfProcessAvailable()) {
        return;
    }
    if (worker::envFlagEnabled(L"TOOLS3000_TEST_MODE")) {
        return;
    }
    if (isWorkerRunning()) {
        return;
    }
    bool installed = false;
    const std::filesystem::path modelDir = DeepOcrEngine::instance().resolveModelDirectory(&installed);
    if (!installed || modelDir.empty()) {
        return;
    }
    const std::string modelTier = DeepOcrEngine::instance().effectiveModelTier();
    if (m_prewarmInFlight.exchange(true, std::memory_order_acq_rel)) {
        return;
    }

    std::filesystem::path overrideExe;
    {
        std::lock_guard<std::mutex> cfgLock(m_configMutex);
        if (m_testOverrideSet) {
            if (!m_testOverrideEnabled) {
                m_prewarmInFlight.store(false, std::memory_order_release);
                return;
            }
            overrideExe = m_testWorkerExePath;
        }
    }
    const std::filesystem::path exePath = worker::resolveHostWorkerExecutablePath(overrideExe);
    if (exePath.empty()) {
        m_prewarmInFlight.store(false, std::memory_order_release);
        return;
    }

    {
        std::lock_guard<std::mutex> pLock(m_prewarmMutex);
        m_prewarmThread.startChained(
            [this, exePath, modelTier, modelDir](std::stop_token st) mutable {
                struct PrewarmGuard {
                    std::atomic<bool>& flag;
                    ~PrewarmGuard() { flag.store(false, std::memory_order_release); }
                } guard{m_prewarmInFlight};
                if (st.stop_requested()) return;
                std::unique_lock<std::mutex> lock(m_mutex, std::try_to_lock);
                if (!lock.owns_lock() || st.stop_requested()) {
                    return;
                }
                if (isChildAliveLocked()) {
                    return;
                }
                const std::string computeBackend = readConfiguredComputeBackend();
                const bool safeCpu = (computeBackend == "cpu") || isSafeCpuModeLatched();
                (void)ensureWorkerConnectedLocked(exePath, modelTier, modelDir, safeCpu, computeBackend);
            });
    }
}

int OcrWorkerClient::resolveEffectiveIdleSecondsLocked() const {
    int overrideIdleSec = 0;
    {
        std::lock_guard<std::mutex> cfgLock(m_configMutex);
        if (m_idleSecondsOverride > 0) {
            overrideIdleSec = m_idleSecondsOverride;
        }
    }
    if (overrideIdleSec > 0) {
        return overrideIdleSec;
    }
    MEMORYSTATUSEX memStatus{};
    memStatus.dwLength = sizeof(memStatus);
    const uint64_t totalPhysBytes = GlobalMemoryStatusEx(&memStatus) ? memStatus.ullTotalPhys : 0ULL;
    const bool isRemote = (GetSystemMetrics(SM_REMOTESESSION) != 0);
    const int adaptiveIdleSec = worker::resolveAdaptiveOcrWorkerIdleSeconds(totalPhysBytes, isRemote);
    const int profileIdleSec = tools3000::core::currentAdaptiveResourceBudgets().ocrWorkerIdleSeconds;
    const int hwIdleSec = (std::max)(adaptiveIdleSec, profileIdleSec);
    const std::string memPolicy = tools3000::core::ConfigManager::instance().get<std::string>(
        "/general/gpuiMemoryPolicy",
        tools3000::core::currentDefaultGpuiMemoryPolicyId());
    static_assert(
        worker::Constants::kAutoExitPolicyOcrIdleCapSeconds ==
            static_cast<int>(tools3000::core::ResourceGovernanceConstants::kOcrWorkerAutoExitCapSec),
        "OCR Worker auto_exit cap must match SystemResourceProfile SSOT");
    const int userIdleMinutes = readConfiguredWorkerIdleMinutes();
    return worker::resolveEffectiveOcrWorkerIdleSeconds(hwIdleSec, memPolicy, userIdleMinutes);
}

bool OcrWorkerClient::ensureWorkerConnectedLocked(
    const std::filesystem::path& exePath,
    const std::string& modelTier,
    const std::filesystem::path& modelDir,
    bool safeCpuMode,
    const std::string& computeBackend,
    bool* outReusedExisting) {
    if (outReusedExisting) *outReusedExisting = false;
    const int idleSec = resolveEffectiveIdleSecondsLocked();
    bool hasTestIdleOverride = false;
    {
        std::lock_guard<std::mutex> cfgLock(m_configMutex);
        hasTestIdleOverride = (m_idleSecondsOverride > 0);
    }
    const bool userExplicitIdle =
        !hasTestIdleOverride &&
        (readConfiguredWorkerIdleMinutes() != worker::Constants::kOcrWorkerIdleMinutesAuto);
    if (m_pipe && isChildAliveLocked() &&
        m_workerTier == modelTier &&
        m_workerModelDir == modelDir &&
        m_workerSafeCpuMode == safeCpuMode &&
        m_workerComputeBackend == computeBackend &&
        m_workerIdleSec == idleSec &&
        m_workerUserExplicitIdle == userExplicitIdle) {
        if (outReusedExisting) *outReusedExisting = true;
        return true;
    }
    closeWorkerLocked(/*sendShutdownCmd=*/true);

    const std::wstring pipeName = worker::makeLocalPipeName(L"OcrWorker");
    worker::ScopedHandle pipeServer(CreateNamedPipeW(
        pipeName.c_str(),
        PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
        1,
        worker::Constants::kPipeBufferBytes,
        worker::Constants::kPipeBufferBytes,
        0,
        nullptr));
    if (!pipeServer) {
        LOG_WARN("OcrWorkerClient: CreateNamedPipeW failed (err={})", GetLastError());
        return false;
    }

    std::vector<std::wstring> args = {
        std::wstring(worker::Constants::kFlagWorkerMode) + worker::Constants::kModeOcr,
        std::wstring(worker::Constants::kFlagPipeName) + pipeName,
        std::wstring(worker::Constants::kFlagParentPid) + std::to_wstring(GetCurrentProcessId()),
        std::wstring(worker::Constants::kFlagIdleSeconds) + std::to_wstring(idleSec),
        std::wstring(worker::Constants::kFlagComputeBackend) +
            tools3000::core::WinUtils::utf8ToWstring(computeBackend),
    };
    if (userExplicitIdle) {
        args.push_back(std::wstring(worker::Constants::kFlagIdleExplicit) + L"1");
    }
    if (safeCpuMode) {
        args.push_back(std::wstring(worker::Constants::kFlagSafeCpuMode) + L"1");
    }

    worker::ScopedHandle childProc;
    DWORD childPid = 0;
    if (!worker::launchHiddenWorkerProcess(
            exePath, args, childProc, &childPid, ABOVE_NORMAL_PRIORITY_CLASS)) {
        LOG_WARN("OcrWorkerClient: failed to spawn OCR worker process (err={})", GetLastError());
        return false;
    }

    if (!worker::waitForPipeClientWithTimeout(
            pipeServer.get(),
            childProc.get(),
            worker::Constants::kPipeConnectTimeoutMs)) {
        LOG_WARN("OcrWorkerClient: timed out waiting for OCR worker pipe handshake (pid={})", childPid);
        TerminateProcess(childProc.get(), 1);
        return false;
    }

    m_pipe = std::move(pipeServer);
    m_childProcess = std::move(childProc);
    m_childPid.store(childPid, std::memory_order_release);
    m_workerTier = modelTier;
    m_workerModelDir = modelDir;
    m_workerComputeBackend = computeBackend;
    m_workerIdleSec = idleSec;
    m_workerUserExplicitIdle = userExplicitIdle;
    m_workerSafeCpuMode = safeCpuMode;
    LOG_INFO("OcrWorkerClient: isolated OCR worker started (pid={}, idleTimeoutSec={}, tier={}, backend={}, safeCpu={})",
             childPid, idleSec, modelTier, computeBackend, safeCpuMode ? "true" : "false");
    return true;
}

bool OcrWorkerClient::runSingleRequestLocked(
    const cv::Mat& bgrImage,
    const std::filesystem::path& modelDir,
    const std::string& modelTier,
    const std::string& scriptMode,
    bool isColdStart,
    std::vector<OcrResult>& outResults,
    DeepOcrRunStats& outStats,
    std::string& outActiveTier,
    const OcrStageCallback& onStage,
    worker::PipeReadStatus* outReadStatus) {
    if (outReadStatus) {
        *outReadStatus = worker::PipeReadStatus::ErrorOrEof;
    }
    if (!m_pipe || !isChildAliveLocked()) return false;
    if (bgrImage.empty() || bgrImage.type() != CV_8UC3) return false;

    const cv::Mat contiguous = bgrImage.isContinuous() ? bgrImage : bgrImage.clone();
    const uint64_t imageBytes = static_cast<uint64_t>(contiguous.total()) * static_cast<uint64_t>(contiguous.elemSize());
    if (imageBytes == 0 || imageBytes > (256ULL * 1024ULL * 1024ULL)) {
        return false;
    }

    const std::wstring shmName = worker::makeLocalObjectName(L"OcrImg");
    const DWORD sizeHigh = static_cast<DWORD>(imageBytes >> 32);
    const DWORD sizeLow = static_cast<DWORD>(imageBytes & 0xFFFFFFFFULL);
    worker::ScopedHandle shmHandle(CreateFileMappingW(
        INVALID_HANDLE_VALUE,
        nullptr,
        PAGE_READWRITE,
        sizeHigh,
        sizeLow,
        shmName.c_str()));
    if (!shmHandle) {
        return false;
    }

    worker::ScopedMapView view(MapViewOfFile(shmHandle.get(), FILE_MAP_WRITE, 0, 0, static_cast<SIZE_T>(imageBytes)));
    if (!view) {
        return false;
    }
    std::memcpy(view.bytes(), contiguous.data, static_cast<size_t>(imageBytes));
    view.reset();

    worker_proto::RequestHeader req{};
    req.command = static_cast<uint32_t>(worker_proto::Command::Recognize);
    worker_proto::RecognizeMeta meta{};
    meta.width = contiguous.cols;
    meta.height = contiguous.rows;
    meta.channels = contiguous.channels();
    meta.stepBytes = static_cast<int32_t>(contiguous.step[0]);
    meta.imageBytes = imageBytes;

    const std::string shmNameUtf8 = tools3000::core::WinUtils::wstringToUtf8(shmName);
    const std::string modelDirUtf8 = tools3000::core::WinUtils::wstringToUtf8(modelDir.wstring());
    const std::string traceId = tools3000::core::TraceId::current();

    if (!worker::writePod(m_pipe.get(), req, /*overlapped=*/true) ||
        !worker::writePod(m_pipe.get(), meta, /*overlapped=*/true) ||
        !worker::writeString(m_pipe.get(), shmNameUtf8, /*overlapped=*/true) ||
        !worker::writeString(m_pipe.get(), modelDirUtf8, /*overlapped=*/true) ||
        !worker::writeString(m_pipe.get(), modelTier, /*overlapped=*/true) ||
        !worker::writeString(m_pipe.get(), scriptMode, /*overlapped=*/true) ||
        !worker::writeString(m_pipe.get(), traceId, /*overlapped=*/true)) {
        if (outReadStatus) {
            *outReadStatus = worker::PipeReadStatus::ErrorOrEof;
        }
        return false;
    }

    return worker_proto::readOcrResults(
        m_pipe.get(),
        outResults,
        outStats,
        outActiveTier,
        /*overlapped=*/true,
        kOcrStageTimeoutMs,
        m_childProcess.get(),
        onStage,
        isColdStart ? kOcrColdStartTimeoutMs : kOcrStageTimeoutMs,
        outReadStatus);
}

OcrWorkerExtractStatus OcrWorkerClient::extractTextEx(
    const cv::Mat& bgrImage,
    const std::filesystem::path& modelDir,
    const std::string& modelTier,
    const std::string& scriptMode,
    std::vector<OcrResult>& outResults,
    DeepOcrRunStats& outStats,
    std::string& outActiveTier,
    const OcrStageCallback& onStage) {
    if (!isOutOfProcessAvailable()) {
        return OcrWorkerExtractStatus::WorkerUnavailable;
    }

    std::filesystem::path overrideExe;
    {
        std::lock_guard<std::mutex> lock(m_configMutex);
        if (m_testOverrideSet) {
            overrideExe = m_testWorkerExePath;
        }
    }
    const std::filesystem::path exePath = worker::resolveHostWorkerExecutablePath(overrideExe);
    if (exePath.empty()) {
        return OcrWorkerExtractStatus::WorkerUnavailable;
    }

    std::lock_guard<std::mutex> lock(m_mutex);
    const auto tWallStart = std::chrono::steady_clock::now();
    const std::string computeBackend = readConfiguredComputeBackend();
    const bool forceCpuByConfig = (computeBackend == "cpu");
    bool safeCpu = forceCpuByConfig || isSafeCpuModeLatched();
    bool triedFreshNormal = false;

    for (int attempt = 0; attempt < 3; ++attempt) {
        const int targetIdleSec = resolveEffectiveIdleSecondsLocked();
        const bool willColdSpawn = !(m_pipe && isChildAliveLocked() &&
            m_workerTier == modelTier &&
            m_workerModelDir == modelDir &&
            m_workerSafeCpuMode == safeCpu &&
            m_workerComputeBackend == computeBackend &&
            m_workerIdleSec == targetIdleSec);
        if (willColdSpawn && onStage) {
            onStage(OcrRecognitionStage::DeepModelLoading, 0u, safeCpu ? "worker_cpu" : "worker");
        }
        bool reusedExisting = false;
        if (!ensureWorkerConnectedLocked(exePath, modelTier, modelDir, safeCpu, computeBackend, &reusedExisting)) {
            if (!safeCpu) {
                engageSafeCpuCooldown("worker_startup_or_handshake_failed");
                safeCpu = true;
                LOG_WARN("OcrWorkerClient: OCR worker startup/handshake failed; retrying in CPU-only safe mode");
                continue;
            }
            LOG_ERROR("OcrWorkerClient: isolated OCR worker unavailable even in CPU-only safe mode; refusing unsafe in-process fallback");
            return OcrWorkerExtractStatus::WorkerFailed;
        }

        worker::PipeReadStatus readStatus = worker::PipeReadStatus::Ok;
        if (runSingleRequestLocked(
                bgrImage, modelDir, modelTier, scriptMode,
                /*isColdStart=*/!reusedExisting,
                outResults, outStats, outActiveTier, onStage, &readStatus)) {
            const DWORD activePid = m_childPid.load(std::memory_order_acquire);
            const bool slowGpuTriggered =
                !safeCpu && computeBackend == "auto" &&
                isPathologicallySlowGpuInference(outStats);
            if (slowGpuTriggered) {
                engageSafeCpuCooldown("pathologically_slow_gpu_inference");
                (void)OcrProbeCache::markExistingAsPreferCpu(outStats.totalMs, "slow_gpu_runtime");
                LOG_WARN("OcrWorkerClient: pathologically slow GPU inference detected (pid={}, total={}ms, rec={}ms, strips={}, backend={}); demoting to CPU safe mode and recycling slow GPU worker",
                         activePid, outStats.totalMs, outStats.recMs, outStats.stripCount, outStats.activeBackend);
                closeWorkerLocked(/*sendShutdownCmd=*/true);
            } else if (!safeCpu) {
                m_consecutiveTimeouts.store(0, std::memory_order_release);
                m_safeCpuUntilUnixSec.store(0, std::memory_order_release);
            }
            const long long wallMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                std::chrono::steady_clock::now() - tWallStart).count();
            LOG_INFO("DeepOcrEngine: isolated worker (pid={}, backend={}, safeCpu={}) recognized {} lines ({} quads -> {} strips, script={}, autoSwitched={}, refineCandidates={}, serverRefined={}) on {}x{} in {} ms (wall={} ms, load={} ms, det={} ms, pack={} ms, rec={} ms, refine={} ms, sessions={}, tier={})",
                     activePid,
                     outStats.activeBackend.empty() ? computeBackend : outStats.activeBackend,
                     safeCpu ? "true" : "false",
                     outResults.size(),
                     outStats.detectedQuads,
                     outStats.stripCount,
                     outStats.detectedScript,
                     outStats.autoScriptSwitched ? "true" : "false",
                     outStats.serverRefineCandidateCount,
                     outStats.serverRefinedCount,
                     bgrImage.cols,
                     bgrImage.rows,
                     outStats.totalMs,
                     wallMs,
                     outStats.loadMs,
                     outStats.detMs,
                     outStats.packMs,
                     outStats.recMs,
                     outStats.refineMs,
                     outStats.activeSessions,
                     outActiveTier);
            return OcrWorkerExtractStatus::Succeeded;
        }

        DWORD exitCode = STILL_ACTIVE;
        if (m_childProcess) {
            GetExitCodeProcess(m_childProcess.get(), &exitCode);
        }
        const DWORD failedPid = m_childPid.load(std::memory_order_acquire);
        const bool isTimeout = (readStatus == worker::PipeReadStatus::Timeout) ||
                               (exitCode == STILL_ACTIVE && readStatus != worker::PipeReadStatus::Aborted);
        const bool isRealCrash = !isTimeout &&
                                 (readStatus == worker::PipeReadStatus::Aborted || isLikelyRealCrashExitCode(exitCode));
        closeWorkerLocked(/*sendShutdownCmd=*/false);

        if (reusedExisting && !triedFreshNormal && !isRealCrash) {
            // 复用的老子进程可能刚好在请求临界点触发闲置自退出，先原模式干净重启一次
            triedFreshNormal = true;
            LOG_INFO("OcrWorkerClient: reused OCR worker (pid={}, exitCode=0x{:X}, timeout={}) disconnected, restarting fresh worker",
                     failedPid, static_cast<unsigned int>(exitCode), isTimeout ? "true" : "false");
            continue;
        }

        if (!safeCpu) {
            if (isTimeout) {
                const int timeoutStreak = m_consecutiveTimeouts.fetch_add(1, std::memory_order_acq_rel) + 1;
                if (timeoutStreak >= kConsecutiveTimeoutsForSafeMode) {
                    engageSafeCpuCooldown("gpu_timeout_threshold_reached");
                    if (computeBackend == "auto") {
                        (void)OcrProbeCache::markExistingAsPreferCpu(
                            static_cast<int64_t>(kOcrColdStartTimeoutMs), "gpu_timeout");
                    }
                    LOG_WARN("OcrWorkerClient: isolated OCR worker timed out {} times (pid={}, exitCode=0x{:X}); latching {}s self-healing CPU safe mode and retrying immediately",
                             timeoutStreak, failedPid, static_cast<unsigned int>(exitCode), kSafeCpuCooldownSeconds);
                } else {
                    LOG_WARN("OcrWorkerClient: isolated OCR worker timed out once (pid={}, exitCode=0x{:X}, streak={}/{}); retrying current request in CPU safe mode without latching session",
                             failedPid, static_cast<unsigned int>(exitCode), timeoutStreak, kConsecutiveTimeoutsForSafeMode);
                }
            } else {
                engageSafeCpuCooldown("worker_crash_or_driver_fault");
                LOG_WARN("OcrWorkerClient: isolated OCR worker crashed or exited abnormally (pid={}, exitCode=0x{:X}); entering {}s self-healing CPU safe mode and retrying once",
                         failedPid, static_cast<unsigned int>(exitCode), kSafeCpuCooldownSeconds);
            }
            safeCpu = true;
            continue;
        }

        LOG_ERROR("OcrWorkerClient: isolated OCR worker failed even in CPU-only safe mode (pid={}, exitCode=0x{:X}, timeout={}); refusing unsafe in-process fallback",
                  failedPid, static_cast<unsigned int>(exitCode), isTimeout ? "true" : "false");
        break;
    }

    return OcrWorkerExtractStatus::WorkerFailed;
}

bool OcrWorkerClient::extractText(
    const cv::Mat& bgrImage,
    const std::filesystem::path& modelDir,
    const std::string& modelTier,
    const std::string& scriptMode,
    std::vector<OcrResult>& outResults,
    DeepOcrRunStats& outStats,
    std::string& outActiveTier) {
    return extractTextEx(bgrImage, modelDir, modelTier, scriptMode, outResults, outStats, outActiveTier) ==
           OcrWorkerExtractStatus::Succeeded;
}

} // namespace tools3000::ocr
