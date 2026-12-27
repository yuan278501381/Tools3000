// ─────────────────────────────────────────────────────────────────────────────
// StudioSessionStore.cpp — 录屏演播室工程自动保存与崩溃恢复引擎实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/recorder/StudioSessionStore.h"
#include "capture/recorder/StudioExportWorker.h"
#include "common/AtomicFile.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <nlohmann/json.hpp>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <condition_variable>
#include <fstream>
#include <mutex>
#include <new>
#include <string_view>
#include <type_traits>
#include <utility>

namespace tools3000::capture {

namespace {

using json = nlohmann::json;

template <typename T>
T safeJsonField(const json& obj, const char* key, const T& fallback) {
    if (!obj.is_object()) return fallback;
    const auto it = obj.find(key);
    if (it == obj.end() || it->is_null()) return fallback;
    try {
        T val = it->get<T>();
        if constexpr (std::is_floating_point_v<T>) {
            if (!std::isfinite(val)) return fallback;
        }
        return val;
    } catch (...) {
        return fallback;
    }
}

bool isRegularNonSymlinkSessionFile(const std::filesystem::path& path, uint64_t* outSize = nullptr) noexcept {
    std::error_code ec;
    const auto status = std::filesystem::symlink_status(path, ec);
    if (ec || status.type() != std::filesystem::file_type::regular) {
        return false;
    }
    if (tools3000::common::pathContainsReparsePoint(path.wstring())) {
        return false;
    }
    const auto sz = std::filesystem::file_size(path, ec);
    if (ec) {
        return false;
    }
    if (outSize) {
        *outSize = static_cast<uint64_t>(sz);
    }
    return true;
}

bool readSessionFileBounded(const std::filesystem::path& path,
                            uint64_t maxBytes,
                            std::string& outText) {
    outText.clear();
    uint64_t fileSize = 0;
    if (!isRegularNonSymlinkSessionFile(path, &fileSize) || fileSize == 0 || fileSize > maxBytes) {
        return false;
    }
    std::ifstream ifs(path, std::ios::binary);
    if (!ifs) {
        return false;
    }
    outText.resize(static_cast<size_t>(fileSize));
    if (!ifs.read(outText.data(), static_cast<std::streamsize>(fileSize))) {
        outText.clear();
        return false;
    }
    return true;
}

bool isValidExistingRawVideoFile(const std::string& rawVideoPathUtf8) noexcept {
    if (rawVideoPathUtf8.empty()) {
        return false;
    }
    const std::wstring wide = tools3000::core::WinUtils::utf8ToWstring(rawVideoPathUtf8);
    if (wide.empty()) {
        return false;
    }
    std::error_code ec;
    const std::filesystem::path fsPath(wide);
    if (!std::filesystem::is_regular_file(fsPath, ec) || ec) {
        return false;
    }
    const auto sz = std::filesystem::file_size(fsPath, ec);
    return !ec && sz > 0;
}

bool isStaleTempArtifact(std::wstring_view lowerName) noexcept {
    constexpr std::wstring_view kPrefix = L"session.t3kstudio.json.";
    constexpr std::wstring_view kSuffix = L".tmp";
    return lowerName.size() > kPrefix.size() + kSuffix.size() &&
           lowerName.starts_with(kPrefix) &&
           lowerName.ends_with(kSuffix);
}

void cleanupStaleTempFiles(const std::filesystem::path& dir) noexcept {
    std::error_code ec;
    if (dir.empty() || !std::filesystem::is_directory(dir, ec) || ec) {
        return;
    }
    for (const auto& entry : std::filesystem::directory_iterator(dir, ec)) {
        if (ec) break;
        const auto p = entry.path();
        const auto st = std::filesystem::symlink_status(p, ec);
        if (ec || st.type() != std::filesystem::file_type::regular) {
            ec.clear();
            continue;
        }
        const std::wstring lower = tools3000::core::WinUtils::toLower(p.filename().wstring());
        if (isStaleTempArtifact(lower)) {
            std::filesystem::remove(p, ec);
            ec.clear();
        }
    }
}

bool isRecoveryAgeValid(int64_t savedAtEpochSec, int64_t nowEpochSec) noexcept {
    if (savedAtEpochSec <= 0) {
        return false;
    }
    const int64_t effectiveNow = (nowEpochSec > 0) ? nowEpochSec : StudioSessionStore::currentEpochSeconds();
    const int64_t ageSec = effectiveNow - savedAtEpochSec;
    return ageSec <= StudioSessionStore::kMaxRecoveryAgeSeconds;
}

} // namespace

// ─────────────────────────────────────────────────────────────────────────────
// Coordinator（独立堆分配 + DLL 模块引用计数保护，彻底杜绝线程池回调 UAF 与死锁）
// ─────────────────────────────────────────────────────────────────────────────

struct StudioSessionStore::Coordinator {
    struct WriterPayload {
        std::shared_ptr<Coordinator> coord;
        HMODULE pinnedModule = nullptr;
        uint64_t expectedEpoch = 0;
    };

    static HMODULE pinCurrentModuleForCallback(const void* fnAddr) noexcept {
        HMODULE hMod = nullptr;
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            reinterpret_cast<LPCWSTR>(fnAddr),
            &hMod);
        return hMod;
    }

    static void notifyAsyncFinished(const std::shared_ptr<Coordinator>& coord) noexcept {
        if (coord && coord->activeAsyncCallbacks.fetch_sub(1, std::memory_order_acq_rel) == 1) {
            std::lock_guard<std::mutex> lk(coord->idleMutex);
            coord->idleCv.notify_all();
        }
    }

    static VOID CALLBACK debounceTimerCallback(PTP_CALLBACK_INSTANCE, PVOID context, PTP_TIMER) {
        auto* coord = static_cast<Coordinator*>(context);
        if (!coord) return;
        if (coord->shuttingDown.load(std::memory_order_acquire)) {
            return;
        }
        if (!coord->bypassTestModeGate && StudioSessionStore::isAutomatedTestSession()) {
            return;
        }

        std::function<std::optional<StudioRecoverySession>()> captureFn;
        std::shared_ptr<Coordinator> selfRef;
        uint64_t expectedEpoch = 0;
        {
            std::lock_guard<std::mutex> lock(coord->stateMutex);
            if (coord->shuttingDown.load(std::memory_order_acquire)) {
                return;
            }
            captureFn = coord->pendingCaptureFn;
            selfRef = coord->weakSelf.lock();
            expectedEpoch = coord->epoch.load(std::memory_order_acquire);
        }
        if (!captureFn || !selfRef) {
            return;
        }

        auto runCaptureAndEnqueue = [selfRef, captureFn = std::move(captureFn), expectedEpoch]() mutable {
            if (selfRef->shuttingDown.load(std::memory_order_acquire) ||
                selfRef->epoch.load(std::memory_order_acquire) != expectedEpoch) {
                return;
            }
            std::optional<StudioRecoverySession> snap;
            try {
                snap = captureFn();
            } catch (const std::exception& ex) {
                LOG_WARN("StudioSessionStore: capture snapshot threw exception: {}", ex.what());
                return;
            } catch (...) {
                LOG_WARN("StudioSessionStore: capture snapshot threw unknown exception");
                return;
            }
            if (!snap.has_value() || snap->rawVideoPathUtf8.empty()) {
                return;
            }
            if (selfRef->shuttingDown.load(std::memory_order_acquire) ||
                selfRef->epoch.load(std::memory_order_acquire) != expectedEpoch) {
                return;
            }
            enqueueWriteSnapshot(selfRef, std::move(*snap), expectedEpoch);
        };

        // 单元测试隔离实例 (bypassTestModeGate=true) 直接在线程池线程捕获并写盘，避免依赖 UI 消息泵；
        // 生产单例在主线程调度器已就绪时先切回 UI 线程拷贝快照，再交回后台线程池完成 JSON 序列化与写盘。
        if (!selfRef->bypassTestModeGate) {
            auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
            if (dispatcher.isInitialized() && !dispatcher.isOwnerThread()) {
                dispatcher.post(std::move(runCaptureAndEnqueue));
                return;
            }
        }
        runCaptureAndEnqueue();
    }

    static void enqueueWriteSnapshot(const std::shared_ptr<Coordinator>& coord,
                                     StudioRecoverySession&& snap,
                                     uint64_t expectedEpoch) {
        if (!coord || coord->shuttingDown.load(std::memory_order_acquire)) {
            return;
        }
        bool shouldLaunchWriter = false;
        {
            std::lock_guard<std::mutex> lock(coord->queueMutex);
            if (coord->shuttingDown.load(std::memory_order_acquire) ||
                coord->epoch.load(std::memory_order_acquire) != expectedEpoch) {
                return;
            }
            coord->pendingWrite = std::move(snap);
            coord->pendingWriteEpoch = expectedEpoch;
            if (!coord->writerActive) {
                coord->writerActive = true;
                shouldLaunchWriter = true;
            }
        }
        if (!shouldLaunchWriter) {
            return;
        }

        HMODULE hMod = pinCurrentModuleForCallback(reinterpret_cast<const void*>(&writerThreadPoolCallback));
        auto* payload = new (std::nothrow) WriterPayload{coord, hMod, expectedEpoch};
        coord->activeAsyncCallbacks.fetch_add(1, std::memory_order_acq_rel);
        if (!payload || !TrySubmitThreadpoolCallback(&writerThreadPoolCallback, payload, nullptr)) {
            delete payload;
            if (hMod) {
                FreeLibrary(hMod);
            }
            std::optional<StudioRecoverySession> fallback;
            uint64_t fallbackEpoch = 0;
            {
                std::lock_guard<std::mutex> lock(coord->queueMutex);
                fallback = std::move(coord->pendingWrite);
                fallbackEpoch = coord->pendingWriteEpoch;
                coord->pendingWrite.reset();
                coord->writerActive = false;
            }
            if (fallback.has_value() &&
                !coord->shuttingDown.load(std::memory_order_acquire) &&
                coord->epoch.load(std::memory_order_acquire) == fallbackEpoch) {
                std::lock_guard<std::mutex> ioLock(coord->ioMutex);
                if (!coord->shuttingDown.load(std::memory_order_acquire) &&
                    coord->epoch.load(std::memory_order_acquire) == fallbackEpoch) {
                    StudioSessionStore::saveSessionToDirectory(coord->resolveDir(), *fallback);
                }
            }
            notifyAsyncFinished(coord);
        }
    }

    static VOID CALLBACK writerThreadPoolCallback(PTP_CALLBACK_INSTANCE instance, PVOID context) {
        auto* payload = static_cast<WriterPayload*>(context);
        if (!payload) return;
        HMODULE hMod = payload->pinnedModule;
        auto coord = std::move(payload->coord);
        delete payload;

        if (hMod && instance) {
            FreeLibraryWhenCallbackReturns(instance, hMod);
        }
        if (!coord) return;

        struct ReleaseOnExit {
            std::shared_ptr<Coordinator> c;
            ~ReleaseOnExit() noexcept { notifyAsyncFinished(c); }
        } rel{coord};

        tools3000::core::ScopedBackgroundIoPriority bgIo;
        while (true) {
            std::optional<StudioRecoverySession> nextSnap;
            uint64_t batchEpoch = 0;
            {
                std::lock_guard<std::mutex> lock(coord->queueMutex);
                if (!coord->pendingWrite.has_value()) {
                    coord->writerActive = false;
                    break;
                }
                nextSnap = std::move(coord->pendingWrite);
                batchEpoch = coord->pendingWriteEpoch;
                coord->pendingWrite.reset();
            }
            if (!nextSnap.has_value()) {
                continue;
            }
            if (coord->shuttingDown.load(std::memory_order_acquire) ||
                coord->epoch.load(std::memory_order_acquire) != batchEpoch) {
                continue;
            }
            try {
                std::lock_guard<std::mutex> ioLock(coord->ioMutex);
                if (coord->shuttingDown.load(std::memory_order_acquire) ||
                    coord->epoch.load(std::memory_order_acquire) != batchEpoch) {
                    continue;
                }
                StudioSessionStore::saveSessionToDirectory(coord->resolveDir(), *nextSnap);
            } catch (const std::exception& ex) {
                LOG_WARN("StudioSessionStore: async recovery write failed: {}", ex.what());
            } catch (...) {
                LOG_WARN("StudioSessionStore: async recovery write threw unknown exception");
            }
        }
    }

    std::filesystem::path resolveDir() const {
        return customDir.empty() ? StudioSessionStore::resolveDefaultRecoveryDir() : customDir;
    }

    std::filesystem::path customDir;
    bool bypassTestModeGate = false;
    std::weak_ptr<Coordinator> weakSelf;

    mutable std::mutex stateMutex;
    std::mutex queueMutex;
    mutable std::mutex ioMutex;
    std::mutex idleMutex;
    std::condition_variable idleCv;

    std::function<std::optional<StudioRecoverySession>()> pendingCaptureFn;
    PTP_TIMER debounceTimer = nullptr;
    std::optional<StudioRecoverySession> pendingWrite;
    uint64_t pendingWriteEpoch = 0;
    bool writerActive = false;

    std::atomic<bool> shuttingDown{false};
    std::atomic<uint64_t> epoch{1};
    std::atomic<int> activeAsyncCallbacks{0};
};

// ─────────────────────────────────────────────────────────────────────────────
// 构造 / 析构 / 单例
// ─────────────────────────────────────────────────────────────────────────────

StudioSessionStore& StudioSessionStore::instance() {
    static StudioSessionStore s_store;
    return s_store;
}

StudioSessionStore::StudioSessionStore(std::filesystem::path customDir, bool bypassTestModeGate)
    : m_coord(std::make_shared<Coordinator>()) {
    m_coord->customDir = std::move(customDir);
    m_coord->bypassTestModeGate = bypassTestModeGate;
    m_coord->weakSelf = m_coord;
}

StudioSessionStore::~StudioSessionStore() {
    shutdown();
}

// ─────────────────────────────────────────────────────────────────────────────
// 静态纯函数与持久化 I/O
// ─────────────────────────────────────────────────────────────────────────────

std::filesystem::path StudioSessionStore::resolveDefaultRecoveryDir() {
    return tools3000::core::WinUtils::getAppDataDirectory() / kRecoveryDirName;
}

std::filesystem::path StudioSessionStore::sessionFilePathForDirectory(const std::filesystem::path& dir) {
    if (dir.empty()) {
        return {};
    }
    return dir / kSessionFileName;
}

std::filesystem::path StudioSessionStore::quarantineDirectoryFor(const std::filesystem::path& dir) {
    if (dir.empty()) {
        return {};
    }
    return dir / kQuarantineDirName;
}

int64_t StudioSessionStore::currentEpochSeconds() noexcept {
    return static_cast<int64_t>(
        std::chrono::duration_cast<std::chrono::seconds>(
            std::chrono::system_clock::now().time_since_epoch()).count());
}

bool StudioSessionStore::isAutomatedTestSession() noexcept {
    wchar_t buf[16]{};
    const DWORD len = GetEnvironmentVariableW(
        L"TOOLS3000_TEST_MODE", buf, static_cast<DWORD>(std::size(buf)));
    return len > 0 && std::wstring_view(buf, len) == L"1";
}

std::string StudioSessionStore::serializeSessionJson(const StudioRecoverySession& session) {
    const int64_t savedAt = (session.savedAtEpochSec > 0)
        ? session.savedAtEpochSec
        : currentEpochSeconds();
    json root{
        {"schemaVersion", kSchemaVersion},
        {"rawVideoPathUtf8", session.rawVideoPathUtf8},
        {"bitrateMbps", std::clamp(session.bitrateMbps, 2, 80)},
        {"recordedDurationSec", (std::isfinite(session.recordedDurationSec) && session.recordedDurationSec >= 0.0)
            ? session.recordedDurationSec : 0.0},
        {"playheadKeptSec", (std::isfinite(session.playheadKeptSec) && session.playheadKeptSec >= 0.0)
            ? session.playheadKeptSec : 0.0},
        {"savedAtEpochSec", savedAt},
        {"recoveryAttemptCount", (std::max)(0, session.recoveryAttemptCount)},
        {"lastRecoveryAttemptEpochSec", (std::max<int64_t>)(0, session.lastRecoveryAttemptEpochSec)},
        {"config", studioRenderConfigToJson(session.config)},
        {"timeline", studioTimelineToJson(session.timeline)},
        {"videoClips", studioClipsToJson(session.videoClips)},
        {"exportOpts", studioExportOptionsToJson(session.exportOpts)},
    };
    return root.dump(-1, ' ', false, nlohmann::json::error_handler_t::replace);
}

bool StudioSessionStore::deserializeSessionJson(const std::string& jsonText, StudioRecoverySession& outSession) {
    outSession = {};
    if (jsonText.empty()) {
        return false;
    }

    const json root = json::parse(jsonText, nullptr, false);
    if (root.is_discarded() || !root.is_object()) {
        return false;
    }

    const int schemaVersion = safeJsonField<int>(root, "schemaVersion", 0);
    if (schemaVersion != kSchemaVersion) {
        return false;
    }

    outSession.schemaVersion = schemaVersion;
    outSession.rawVideoPathUtf8 = safeJsonField<std::string>(root, "rawVideoPathUtf8", {});
    if (outSession.rawVideoPathUtf8.empty()) {
        return false;
    }

    outSession.bitrateMbps = std::clamp(safeJsonField<int>(root, "bitrateMbps", 12), 2, 80);
    outSession.recordedDurationSec = (std::max)(0.0, safeJsonField<double>(root, "recordedDurationSec", 0.0));
    outSession.playheadKeptSec = (std::max)(0.0, safeJsonField<double>(root, "playheadKeptSec", 0.0));
    outSession.savedAtEpochSec = safeJsonField<int64_t>(root, "savedAtEpochSec", 0);
    outSession.recoveryAttemptCount = (std::max)(0, safeJsonField<int>(root, "recoveryAttemptCount", 0));
    outSession.lastRecoveryAttemptEpochSec = (std::max<int64_t>)(0, safeJsonField<int64_t>(root, "lastRecoveryAttemptEpochSec", 0));

    if (const auto it = root.find("config"); it != root.end() && it->is_object()) {
        studioRenderConfigFromJson(*it, outSession.config);
    }
    if (const auto it = root.find("timeline"); it != root.end() && it->is_object()) {
        studioTimelineFromJson(*it, outSession.timeline);
    }
    if (const auto it = root.find("videoClips"); it != root.end() && it->is_array()) {
        studioClipsFromJson(*it, outSession.videoClips);
    }
    if (const auto it = root.find("exportOpts"); it != root.end() && it->is_object()) {
        studioExportOptionsFromJson(*it, outSession.exportOpts);
    }
    return true;
}

bool StudioSessionStore::saveSessionToDirectory(const std::filesystem::path& dir,
                                                const StudioRecoverySession& session) {
    if (dir.empty() || session.rawVideoPathUtf8.empty()) {
        return false;
    }
    if (!tools3000::common::ensureDirectorySafeNoReparse(dir.wstring())) {
        LOG_WARN("StudioSessionStore: failed to create safe recovery directory");
        return false;
    }

    const std::string payload = serializeSessionJson(session);
    if (payload.empty() || payload.size() > kMaxSessionFileBytes) {
        LOG_WARN("StudioSessionStore: serialized recovery payload exceeds safety cap ({} bytes)", payload.size());
        return false;
    }

    const std::filesystem::path targetPath = sessionFilePathForDirectory(dir);
    if (!tools3000::common::atomicWriteBinaryFileWithFlush(targetPath.wstring(), payload, true)) {
        LOG_WARN("StudioSessionStore: atomic write of studio recovery session failed");
        return false;
    }

    cleanupStaleTempFiles(dir);
    return true;
}

std::optional<StudioRecoverySession> StudioSessionStore::loadRecoverableSessionFromDirectory(
    const std::filesystem::path& dir,
    int64_t nowEpochSec,
    bool autoCleanInvalid) {
    if (dir.empty()) {
        return std::nullopt;
    }
    const std::filesystem::path sessionPath = sessionFilePathForDirectory(dir);
    std::error_code existsEc;
    if (!std::filesystem::exists(sessionPath, existsEc) || existsEc) {
        return std::nullopt;
    }

    auto cleanIfRequested = [&]() {
        if (autoCleanInvalid) {
            clearRecoveryDirectory(dir);
        }
    };

    std::string rawJson;
    if (!readSessionFileBounded(sessionPath, kMaxSessionFileBytes, rawJson)) {
        LOG_INFO("StudioSessionStore: removing unreadable or oversized studio recovery file");
        cleanIfRequested();
        return std::nullopt;
    }

    StudioRecoverySession session{};
    if (!deserializeSessionJson(rawJson, session)) {
        LOG_INFO("StudioSessionStore: removing corrupted or incompatible studio recovery file");
        cleanIfRequested();
        return std::nullopt;
    }

    if (!isRecoveryAgeValid(session.savedAtEpochSec, nowEpochSec)) {
        LOG_INFO("StudioSessionStore: removing expired studio recovery session (savedAt={})",
                 session.savedAtEpochSec);
        cleanIfRequested();
        return std::nullopt;
    }

    if (!isValidExistingRawVideoFile(session.rawVideoPathUtf8)) {
        LOG_INFO("StudioSessionStore: removing stale studio recovery session with missing raw video: {}",
                 session.rawVideoPathUtf8);
        cleanIfRequested();
        return std::nullopt;
    }

    return session;
}

bool StudioSessionStore::quarantinePoisonSessionInDirectory(
    const std::filesystem::path& dir,
    int64_t nowEpochSec,
    std::filesystem::path* outQuarantinedPath) {
    if (outQuarantinedPath) {
        outQuarantinedPath->clear();
    }
    if (dir.empty()) {
        return false;
    }
    const std::filesystem::path srcPath = sessionFilePathForDirectory(dir);
    if (!isRegularNonSymlinkSessionFile(srcPath)) {
        cleanupStaleTempFiles(dir);
        return false;
    }

    const std::filesystem::path quarantineDir = quarantineDirectoryFor(dir);
    if (!tools3000::common::ensureDirectorySafeNoReparse(quarantineDir.wstring())) {
        LOG_WARN("StudioSessionStore: failed to create safe quarantine directory");
        return false;
    }

    const int64_t ts = (nowEpochSec > 0) ? nowEpochSec : currentEpochSeconds();
    const DWORD pid = GetCurrentProcessId();
    std::error_code ec;
    std::filesystem::path dstPath;
    for (int seq = 0; seq < 100; ++seq) {
        const std::wstring name = (seq == 0)
            ? (L"session_poison_" + std::to_wstring(ts) + L"_" + std::to_wstring(pid) + L".t3kstudio.json")
            : (L"session_poison_" + std::to_wstring(ts) + L"_" + std::to_wstring(pid) + L"_" + std::to_wstring(seq) + L".t3kstudio.json");
        const std::filesystem::path candidate = quarantineDir / name;
        if (!std::filesystem::exists(candidate, ec) || ec) {
            dstPath = candidate;
            break;
        }
    }
    if (dstPath.empty()) {
        dstPath = quarantineDir / (L"session_poison_" + std::to_wstring(ts) + L".t3kstudio.json");
    }

    bool moved = (MoveFileExW(
        srcPath.c_str(),
        dstPath.c_str(),
        MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) != FALSE);
    if (!moved) {
        // 兜底原子写副本再移除源会话文件（严禁触碰原始 MP4 视频文件）
        std::string payload;
        if (readSessionFileBounded(srcPath, kMaxSessionFileBytes, payload) &&
            tools3000::common::atomicWriteBinaryFileWithFlush(dstPath.wstring(), payload, true)) {
            std::filesystem::remove(srcPath, ec);
            moved = !std::filesystem::exists(srcPath, ec);
        }
    }
    cleanupStaleTempFiles(dir);
    if (moved && outQuarantinedPath) {
        *outQuarantinedPath = dstPath;
    }
    return moved;
}

StudioRecoveryGateResult StudioSessionStore::beginRecoveryAttemptFromDirectory(
    const std::filesystem::path& dir,
    int64_t nowEpochSec,
    bool autoCleanInvalid) {
    StudioRecoveryGateResult result{};
    if (dir.empty()) {
        return result;
    }
    auto sessionOpt = loadRecoverableSessionFromDirectory(dir, nowEpochSec, autoCleanInvalid);
    if (!sessionOpt.has_value()) {
        return result;
    }

    StudioRecoverySession session = std::move(*sessionOpt);
    const int64_t effectiveNow = (nowEpochSec > 0) ? nowEpochSec : currentEpochSeconds();
    result.previousAttemptCount = (std::max)(0, session.recoveryAttemptCount);
    result.preservedRawVideoPathUtf8 = session.rawVideoPathUtf8;

    // 毒丸熔断判定：连续达到上限仍未稳定运行，立即将毒丸会话 JSON 移至 quarantine/ 隔离，原片 MP4 100% 留存
    if (result.previousAttemptCount >= kMaxRecoveryAttemptsBeforeQuarantine) {
        (void)quarantinePoisonSessionInDirectory(dir, effectiveNow, &result.quarantinedSessionPath);
        result.decision = StudioRecoveryGateDecision::Quarantined;
        return result;
    }

    // 在加载/渲染恢复会话前同步将 attempt+1 原子落盘，确保即使 1 秒内硬崩溃下次重启也必然看到计数递增
    session.recoveryAttemptCount = result.previousAttemptCount + 1;
    session.lastRecoveryAttemptEpochSec = effectiveNow;
    if (!saveSessionToDirectory(dir, session)) {
        LOG_WARN("StudioSessionStore: failed to persist incremented recoveryAttemptCount, quarantining to prevent boot loop");
        (void)quarantinePoisonSessionInDirectory(dir, effectiveNow, &result.quarantinedSessionPath);
        result.decision = StudioRecoveryGateDecision::Quarantined;
        return result;
    }

    result.decision = StudioRecoveryGateDecision::ProceedRecovery;
    result.session = std::move(session);
    return result;
}

bool StudioSessionStore::markRecoveryStableInDirectory(const std::filesystem::path& dir, int64_t nowEpochSec) {
    if (dir.empty()) {
        return false;
    }
    const std::filesystem::path sessionPath = sessionFilePathForDirectory(dir);
    std::error_code ec;
    if (!std::filesystem::exists(sessionPath, ec) || ec) {
        return true;
    }
    auto sessionOpt = loadRecoverableSessionFromDirectory(dir, nowEpochSec, /*autoCleanInvalid=*/false);
    if (!sessionOpt.has_value()) {
        return false;
    }
    if (sessionOpt->recoveryAttemptCount == 0 && sessionOpt->lastRecoveryAttemptEpochSec == 0) {
        return true;
    }
    sessionOpt->recoveryAttemptCount = 0;
    sessionOpt->lastRecoveryAttemptEpochSec = 0;
    return saveSessionToDirectory(dir, *sessionOpt);
}

bool StudioSessionStore::hasRecoverableSessionOnDisk(const std::filesystem::path& dir,
                                                     int64_t nowEpochSec) {
    if (dir.empty()) {
        return false;
    }
    const std::filesystem::path sessionPath = sessionFilePathForDirectory(dir);
    std::string rawJson;
    if (!readSessionFileBounded(sessionPath, kMaxSessionFileBytes, rawJson)) {
        return false;
    }
    const json root = json::parse(rawJson, nullptr, false);
    if (root.is_discarded() || !root.is_object()) {
        return false;
    }
    if (safeJsonField<int>(root, "schemaVersion", 0) != kSchemaVersion) {
        return false;
    }
    const int64_t savedAt = safeJsonField<int64_t>(root, "savedAtEpochSec", 0);
    if (!isRecoveryAgeValid(savedAt, nowEpochSec)) {
        return false;
    }
    const std::string rawVideoPathUtf8 = safeJsonField<std::string>(root, "rawVideoPathUtf8", {});
    return isValidExistingRawVideoFile(rawVideoPathUtf8);
}

void StudioSessionStore::clearRecoveryDirectory(const std::filesystem::path& dir) {
    if (dir.empty()) {
        return;
    }
    std::error_code ec;
    const std::filesystem::path sessionPath = sessionFilePathForDirectory(dir);
    if (std::filesystem::exists(sessionPath, ec) && !ec) {
        std::filesystem::remove(sessionPath, ec);
    }
    cleanupStaleTempFiles(dir);
}

// ─────────────────────────────────────────────────────────────────────────────
// 运行期生命周期与防抖写盘编排
// ─────────────────────────────────────────────────────────────────────────────

std::filesystem::path StudioSessionStore::effectiveRecoveryDir() const {
    return m_coord ? m_coord->resolveDir() : resolveDefaultRecoveryDir();
}

std::optional<StudioRecoverySession> StudioSessionStore::loadRecoverableSession(
    int64_t nowEpochSec,
    bool autoCleanInvalid) const {
    if (!m_coord) return std::nullopt;
    std::lock_guard<std::mutex> ioLock(m_coord->ioMutex);
    return loadRecoverableSessionFromDirectory(m_coord->resolveDir(), nowEpochSec, autoCleanInvalid);
}

StudioRecoveryGateResult StudioSessionStore::beginRecoveryAttempt(
    int64_t nowEpochSec,
    bool autoCleanInvalid) {
    if (!m_coord) return {};
    m_coord->epoch.fetch_add(1, std::memory_order_acq_rel);
    cancelPendingTimerAndQueueLockedOutside();
    std::lock_guard<std::mutex> ioLock(m_coord->ioMutex);
    return beginRecoveryAttemptFromDirectory(m_coord->resolveDir(), nowEpochSec, autoCleanInvalid);
}

bool StudioSessionStore::markRecoveryStable(int64_t nowEpochSec) {
    if (!m_coord) return false;
    m_coord->epoch.fetch_add(1, std::memory_order_acq_rel);
    cancelPendingTimerAndQueueLockedOutside();
    std::lock_guard<std::mutex> ioLock(m_coord->ioMutex);
    return markRecoveryStableInDirectory(m_coord->resolveDir(), nowEpochSec);
}

bool StudioSessionStore::hasRecoverableSession(int64_t nowEpochSec) const {
    if (!m_coord) return false;
    std::lock_guard<std::mutex> ioLock(m_coord->ioMutex);
    return hasRecoverableSessionOnDisk(m_coord->resolveDir(), nowEpochSec);
}

void StudioSessionStore::cancelPendingTimerAndQueueLockedOutside() noexcept {
    if (!m_coord) return;
    PTP_TIMER timerToClose = nullptr;
    {
        std::lock_guard<std::mutex> lock(m_coord->stateMutex);
        timerToClose = std::exchange(m_coord->debounceTimer, nullptr);
        m_coord->pendingCaptureFn = nullptr;
    }
    {
        std::lock_guard<std::mutex> qlock(m_coord->queueMutex);
        m_coord->pendingWrite.reset();
    }
    if (timerToClose) {
        SetThreadpoolTimer(timerToClose, nullptr, 0, 0);
        WaitForThreadpoolTimerCallbacks(timerToClose, TRUE);
        CloseThreadpoolTimer(timerToClose);
    }
}

void StudioSessionStore::saveImmediate(const StudioRecoverySession& session) {
    if (!m_coord || session.rawVideoPathUtf8.empty()) {
        return;
    }
    if (!m_coord->bypassTestModeGate && isAutomatedTestSession()) {
        return;
    }
    if (m_coord->shuttingDown.load(std::memory_order_acquire)) {
        return;
    }

    m_coord->epoch.fetch_add(1, std::memory_order_acq_rel);
    cancelPendingTimerAndQueueLockedOutside();

    std::lock_guard<std::mutex> ioLock(m_coord->ioMutex);
    saveSessionToDirectory(m_coord->resolveDir(), session);
}

void StudioSessionStore::scheduleDebouncedSave(
    std::function<std::optional<StudioRecoverySession>()> captureSnapshotFn) {
    if (!m_coord || !captureSnapshotFn) {
        return;
    }
    if (m_coord->shuttingDown.load(std::memory_order_acquire)) {
        return;
    }
    if (!m_coord->bypassTestModeGate && isAutomatedTestSession()) {
        return;
    }

    std::lock_guard<std::mutex> lock(m_coord->stateMutex);
    if (m_coord->shuttingDown.load(std::memory_order_acquire)) {
        return;
    }
    m_coord->pendingCaptureFn = std::move(captureSnapshotFn);
    if (!m_coord->debounceTimer) {
        m_coord->debounceTimer = CreateThreadpoolTimer(
            &Coordinator::debounceTimerCallback, m_coord.get(), nullptr);
        if (!m_coord->debounceTimer) {
            return;
        }
    }

    const int64_t rel100ns = -static_cast<int64_t>(kDebounceDelayMs) * 10000LL;
    FILETIME dueTime{};
    dueTime.dwLowDateTime = static_cast<DWORD>(static_cast<uint64_t>(rel100ns) & 0xFFFFFFFFULL);
    dueTime.dwHighDateTime = static_cast<DWORD>(static_cast<uint64_t>(rel100ns) >> 32);
    SetThreadpoolTimer(m_coord->debounceTimer, &dueTime, 0, 25);
}

void StudioSessionStore::clearActiveRecovery() {
    if (!m_coord) return;
    m_coord->epoch.fetch_add(1, std::memory_order_acq_rel);
    cancelPendingTimerAndQueueLockedOutside();

    std::lock_guard<std::mutex> ioLock(m_coord->ioMutex);
    clearRecoveryDirectory(m_coord->resolveDir());
}

void StudioSessionStore::shutdown() {
    if (!m_coord) return;
    m_coord->shuttingDown.store(true, std::memory_order_release);
    m_coord->epoch.fetch_add(1, std::memory_order_acq_rel);
    cancelPendingTimerAndQueueLockedOutside();
    waitForAsyncCallbacks(2500);
}

void StudioSessionStore::waitForAsyncCallbacks(uint32_t timeoutMs) noexcept {
    if (!m_coord) return;
    const ULONGLONG deadline = GetTickCount64() + static_cast<ULONGLONG>(timeoutMs);
    while (m_coord->activeAsyncCallbacks.load(std::memory_order_acquire) > 0) {
        MSG msg{};
        for (int spin = 0; spin < 16 && PeekMessageW(&msg, nullptr, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE); ++spin) {
        }
        if (GetTickCount64() >= deadline) {
            break;
        }
        std::unique_lock<std::mutex> lk(m_coord->idleMutex);
        m_coord->idleCv.wait_for(lk, std::chrono::milliseconds(5), [&]() {
            return m_coord->activeAsyncCallbacks.load(std::memory_order_acquire) <= 0;
        });
    }
}

} // namespace tools3000::capture
