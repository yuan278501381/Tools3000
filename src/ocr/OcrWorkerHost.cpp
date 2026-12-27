// ─────────────────────────────────────────────────────────────────────────────
// OcrWorkerHost.cpp — 独立短命 OCR Worker 进程服务端主循环实现
//
// 职责:
//   1. 连接宿主创建的命名管道，等待零拷贝共享内存图像识别请求
//   2. 复用进程内 DeepOcrEngine (DirectML GPU + CompactBatchCascade) 完成高精度识别并序列化回传
//   3. 两阶段智能热保活：
//      - 阶段 1（闲置 45s）：不杀进程、不销毁已编译 DirectML Session，仅调用 trimIdleMemory()
//        执行 DXGI Trim + 物理工作集收缩，实现低内存常驻与 0ms 热启动
//      - 阶段 2（累计闲置 3 分钟 / 低内存<=16GB 或 RDP 为 60s / 或测试短超时）：仍无新请求、收到 Shutdown 或父进程退出时
//        优雅结束进程，由操作系统 100% 彻底回收 DirectML / ONNX Runtime / 显卡驱动全部虚拟提交与线程
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#include "ocr/OcrWorkerHost.h"
#include "ocr/OcrWorkerProtocol.h"
#include "ocr/DeepOcrEngine.h"
#include "capture/CaptureWorkerCommon.h"
#include "core/utils/TraceId.h"
#include "core/utils/WinUtils.h"

#include <opencv2/core.hpp>
#include <winrt/base.h>

#include <algorithm>
#include <cstdlib>
#include <exception>
#include <filesystem>
#include <optional>
#include <string>
#include <vector>

namespace tools3000::ocr {

namespace {

worker::ScopedHandle connectOverlappedPipeClient(const std::wstring& pipeName, DWORD timeoutMs) {
    const uint64_t deadline = GetTickCount64() + timeoutMs;
    while (true) {
        HANDLE h = CreateFileW(
            pipeName.c_str(),
            GENERIC_READ | GENERIC_WRITE,
            0,
            nullptr,
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            nullptr);
        if (h != INVALID_HANDLE_VALUE) {
            return worker::ScopedHandle(h);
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

} // namespace

int runOcrWorkerProcess(int argc, const wchar_t* const* argv) {
    const std::wstring pipeName = worker::findCliOptionValue(argc, argv, worker::Constants::kFlagPipeName);
    if (pipeName.empty()) {
        return 2;
    }

    const std::wstring parentPidStr = worker::findCliOptionValue(argc, argv, worker::Constants::kFlagParentPid);
    const DWORD parentPid = parentPidStr.empty() ? 0u : static_cast<DWORD>(std::wcstoul(parentPidStr.c_str(), nullptr, 10));

    const std::wstring idleStr = worker::findCliOptionValue(argc, argv, worker::Constants::kFlagIdleSeconds);
    int idleSec = worker::Constants::kDefaultOcrWorkerIdleSeconds;
    if (!idleStr.empty()) {
        wchar_t* endPtr = nullptr;
        const long parsed = std::wcstol(idleStr.c_str(), &endPtr, 10);
        if (endPtr != idleStr.c_str()) {
            if (parsed == 0) {
                idleSec = 0; // 本次会话常驻（仅 Stage-1 软修剪，永不因闲置退出）
            } else if (parsed >= 1 && parsed <= worker::Constants::kOcrWorkerMaxIdleSeconds) {
                idleSec = static_cast<int>(parsed);
            } else if (parsed > worker::Constants::kOcrWorkerMaxIdleSeconds) {
                idleSec = worker::Constants::kOcrWorkerMaxIdleSeconds;
            }
        }
    }

    const std::wstring idleExplicitStr = worker::findCliOptionValue(argc, argv, worker::Constants::kFlagIdleExplicit);
    const bool userExplicitIdle =
        (idleExplicitStr == L"1" || idleExplicitStr == L"true" || idleExplicitStr == L"TRUE");

    worker::ScopedHandle abortEvent(CreateEventW(nullptr, TRUE, FALSE, nullptr));
    worker::ParentProcessWatchdog watchdog(parentPid, [&abortEvent]() {
        if (abortEvent) SetEvent(abortEvent.get());
    });

    const std::wstring backendStrW = worker::findCliOptionValue(argc, argv, worker::Constants::kFlagComputeBackend);
    const std::string computeBackend = backendStrW.empty()
        ? std::string("auto")
        : worker::normalizeOcrComputeBackend(tools3000::core::WinUtils::wstringToUtf8(backendStrW));
    DeepOcrEngine::instance().setComputeBackendOverrideForWorker(computeBackend);

    const std::wstring safeCpuStr = worker::findCliOptionValue(argc, argv, worker::Constants::kFlagSafeCpuMode);
    if (safeCpuStr == L"1" || safeCpuStr == L"true" || safeCpuStr == L"TRUE" || computeBackend == "cpu") {
        DeepOcrEngine::instance().setForceCpuOnlyModeForWorker(true);
    }

    // Worker 自身靠进程退出回收 100% 驱动内存，禁用内部二次闲置卸载线程以免重复竞态
    DeepOcrEngine::instance().setIdleUnloadTimeoutForTest(0);

    worker::ScopedHandle pipe = connectOverlappedPipeClient(pipeName, worker::Constants::kPipeConnectTimeoutMs);
    if (!pipe) {
        return 3;
    }

    MEMORYSTATUSEX memStatus{};
    memStatus.dwLength = sizeof(memStatus);
    const uint64_t totalPhysBytes = GlobalMemoryStatusEx(&memStatus) ? memStatus.ullTotalPhys : 0ULL;
    const bool isRemoteSession = (GetSystemMetrics(SM_REMOTESESSION) != 0);
    const int adaptiveSoftTrimSec = worker::resolveAdaptiveOcrWorkerSoftTrimSeconds(totalPhysBytes, isRemoteSession);

    int activeIdleSec = idleSec;
    worker::OcrWorkerIdleSchedule idleSchedule = worker::computeOcrWorkerIdleSchedule(
        activeIdleSec, adaptiveSoftTrimSec);
    bool enableSoftTrimStage = idleSchedule.enableSoftTrim;
    bool disableIdleExit = idleSchedule.disableIdleExit;
    DWORD stage1TimeoutMs = static_cast<DWORD>(idleSchedule.stage1Seconds) * 1000u;
    DWORD stage2TimeoutMs = disableIdleExit
        ? INFINITE
        : static_cast<DWORD>(idleSchedule.stage2Seconds) * 1000u;
    auto updateIdleScheduleForSeconds = [&](int targetIdleSec) {
        if (targetIdleSec == activeIdleSec) {
            return;
        }
        activeIdleSec = targetIdleSec;
        idleSchedule = worker::computeOcrWorkerIdleSchedule(activeIdleSec, adaptiveSoftTrimSec);
        enableSoftTrimStage = idleSchedule.enableSoftTrim;
        disableIdleExit = idleSchedule.disableIdleExit;
        stage1TimeoutMs = static_cast<DWORD>(idleSchedule.stage1Seconds) * 1000u;
        stage2TimeoutMs = disableIdleExit
            ? INFINITE
            : static_cast<DWORD>(idleSchedule.stage2Seconds) * 1000u;
    };

    bool softTrimmedThisIdle = false;
    bool pendingPostCompileTrim = false;
    std::string lastAppliedModelDirUtf8;

    while (true) {
        worker_proto::RequestHeader req{};
        const DWORD waitTimeoutMs = pendingPostCompileTrim
            ? (std::min<DWORD>)(worker::Constants::kPostCompileOcrSoftTrimMs, stage1TimeoutMs)
            : ((!softTrimmedThisIdle) ? stage1TimeoutMs : stage2TimeoutMs);
        const worker::PipeReadStatus readSt = worker::readPodWithStatus(
            pipe.get(), req, /*overlapped=*/true, waitTimeoutMs, abortEvent.get());

        if (readSt == worker::PipeReadStatus::Timeout) {
            if (pendingPostCompileTrim) {
                // 冷启首次编译 DirectML Session 后 2s 即时软修剪：保留热桶 0ms 响应，立即归还编译期瞬态尖峰内存
                DeepOcrEngine::instance().trimIdleMemory();
                pendingPostCompileTrim = false;
                continue;
            }
            if (enableSoftTrimStage && !softTrimmedThisIdle) {
                // 阶段 1（默认闲置 45~90s）：保留进程与已编译 DirectML Session，仅执行 DXGI Trim + 物理工作集软修剪
                DeepOcrEngine::instance().trimIdleMemory();
                softTrimmedThisIdle = true;
                continue;
            }
            if (disableIdleExit) {
                // 会话常驻模式（idleSec == 0）：永不因闲置退出，仅响应新请求、Shutdown 命令或父进程退出
                continue;
            }
            // 阶段 2（累计闲置达到 idleSec）：仍无新请求则优雅退场，OS 100% 回收物理+虚拟内存
            break;
        }
        if (readSt != worker::PipeReadStatus::Ok) {
            // 管道关闭或父进程死亡均视为正常收官退场
            break;
        }
        softTrimmedThisIdle = false;

        if (req.magic != worker_proto::kProtocolMagic || req.version != worker_proto::kProtocolVersion) {
            break;
        }

        const auto cmd = static_cast<worker_proto::Command>(req.command);
        if (cmd == worker_proto::Command::Shutdown) {
            break;
        }
        if (cmd == worker_proto::Command::Ping) {
            worker_proto::ResponseHeader resp{};
            resp.status = 0;
            resp.lineCount = 0;
            if (!worker::writePod(pipe.get(), resp, /*overlapped=*/true)) {
                break;
            }
            continue;
        }
        if (cmd != worker_proto::Command::Recognize) {
            break;
        }

        worker_proto::RecognizeMeta meta{};
        std::string shmNameUtf8;
        std::string modelDirUtf8;
        std::string modelTier;
        std::string scriptMode;
        std::string traceId;
        if (!worker::readPod(pipe.get(), meta, /*overlapped=*/true, 10000, abortEvent.get()) ||
            !worker::readString(pipe.get(), shmNameUtf8, /*overlapped=*/true, 10000, abortEvent.get()) ||
            !worker::readString(pipe.get(), modelDirUtf8, /*overlapped=*/true, 10000, abortEvent.get()) ||
            !worker::readString(pipe.get(), modelTier, /*overlapped=*/true, 10000, abortEvent.get()) ||
            !worker::readString(pipe.get(), scriptMode, /*overlapped=*/true, 10000, abortEvent.get()) ||
            !worker::readString(pipe.get(), traceId, /*overlapped=*/true, 10000, abortEvent.get())) {
            break;
        }

        if (meta.width <= 0 || meta.height <= 0 || meta.channels != 3 || meta.stepBytes < meta.width * 3 ||
            meta.imageBytes < static_cast<uint64_t>(meta.stepBytes) * static_cast<uint64_t>(meta.height)) {
            worker_proto::ResponseHeader errResp{};
            errResp.status = 1;
            worker::writePod(pipe.get(), errResp, /*overlapped=*/true);
            continue;
        }

        const std::wstring shmName = tools3000::core::WinUtils::utf8ToWstring(shmNameUtf8);
        worker::ScopedHandle shm(OpenFileMappingW(FILE_MAP_READ, FALSE, shmName.c_str()));
        worker::ScopedMapView view(shm ? MapViewOfFile(shm.get(), FILE_MAP_READ, 0, 0, static_cast<SIZE_T>(meta.imageBytes)) : nullptr);
        if (!view) {
            worker_proto::ResponseHeader errResp{};
            errResp.status = 2;
            worker::writePod(pipe.get(), errResp, /*overlapped=*/true);
            continue;
        }

        // 透传 TraceID、自定义模型目录（仅路径变化时应用，杜绝重复触发模型释放）与档位配置
        std::optional<tools3000::core::TraceId::Scope> traceScope;
        if (!traceId.empty()) {
            traceScope.emplace(traceId);
        }
        if (!modelDirUtf8.empty() && modelDirUtf8 != lastAppliedModelDirUtf8) {
            DeepOcrEngine::instance().setCustomModelDirectoryForTest(
                std::filesystem::path(tools3000::core::WinUtils::utf8ToWstring(modelDirUtf8)));
            lastAppliedModelDirUtf8 = modelDirUtf8;
        }
        if (!modelTier.empty()) {
            DeepOcrEngine::instance().setModelTierOverrideForWorker(modelTier);
        }

        // 只读共享内存直接包装 cv::Mat 头（零拷贝！）
        cv::Mat sharedView(meta.height, meta.width, CV_8UC3, view.bytes(), static_cast<size_t>(meta.stepBytes));
        std::vector<OcrResult> results;
        DeepOcrRunStats stats{};
        std::string activeTier = "mobile";
        bool inferFailed = false;
        DeepOcrEngine::instance().setStageCallback(
            [pipeHandle = pipe.get()](OcrRecognitionStage stage, uint32_t count, const std::string& detail) {
                worker_proto::writeStageEvent(pipeHandle, stage, count, detail, /*overlapped=*/true);
            });
        // 主动发送首条心跳帧，确认请求已接管并刷新宿主侧阶段超时计时器
        worker_proto::writeStageHeartbeat(pipe.get(), "worker_accepted", /*overlapped=*/true);
        const uint64_t compileEpochBefore = DeepOcrEngine::instance().sessionCompileEpoch();
        try {
            results = DeepOcrEngine::instance().extractText(sharedView, scriptMode);
            stats = DeepOcrEngine::instance().lastRunStats();
            activeTier = DeepOcrEngine::instance().effectiveModelTier();
            if (stats.activeTier.empty()) {
                stats.activeTier = activeTier;
            }
            if (stats.engineGeneration.empty()) {
                stats.engineGeneration = DeepOcrEngine::instance().installedEngineGeneration();
            }
            if (stats.activeBackend.empty() || stats.activeBackend == "none") {
                stats.activeBackend = DeepOcrEngine::instance().lastActiveBackendName();
            }
            if (DeepOcrEngine::instance().lastExtractFailed()) {
                inferFailed = true;
            }
        } catch (const winrt::hresult_error&) {
            inferFailed = true;
        } catch (const std::exception&) {
            inferFailed = true;
        } catch (...) {
            inferFailed = true;
        }
        DeepOcrEngine::instance().setStageCallback({});

        view.reset();
        shm.reset();

        if (inferFailed) {
            worker_proto::ResponseHeader errResp{};
            errResp.status = 3;
            if (!worker::writePod(pipe.get(), errResp, /*overlapped=*/true)) {
                break;
            }
            continue;
        }

        if (!worker_proto::writeOcrResults(pipe.get(), results, stats, activeTier, /*overlapped=*/true)) {
            break;
        }
        const bool usedOpenCvCpu = (stats.activeBackend == "opencv_dnn_cpu");
        if (DeepOcrEngine::instance().sessionCompileEpoch() > compileEpochBefore || usedOpenCvCpu) {
            // WinML 首次编译桶或 OpenCV DNN CPU 完成单次推理后 2s 即时瘦身：
            // OpenCV 路径将主动释放内部几百 MB FP32 卷积特征图缓存并归还 CRT 堆，WinML 路径仅 DXGI Trim 保持 0ms 热启
            pendingPostCompileTrim = true;
        }
        const int backendAdjustedIdleSec = worker::resolveBackendAdjustedOcrWorkerIdleSeconds(
            idleSec, userExplicitIdle, stats.activeBackend);
        updateIdleScheduleForSeconds(backendAdjustedIdleSec);
    }

    pipe.reset();
    DeepOcrEngine::instance().shutdown();
    watchdog.stop();
    return 0;
}

} // namespace tools3000::ocr
