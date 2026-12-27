// ─────────────────────────────────────────────────────────────────────────────
// PinSessionStore.cpp — 桌面贴图跨重启会话持久化、孤儿清理与多屏安全钳位实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinSessionStore.h"
#include "capture/core/PinGifDecoder.h"
#include "common/AtomicFile.h"
#include "core/config/ConfigManager.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/logger/Logger.h"
#include "core/utils/ProcessShutdownCoordinator.h"
#include "core/utils/WinUtils.h"

#include <nlohmann/json.hpp>
#include <opencv2/imgcodecs.hpp>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <condition_variable>
#include <cwctype>
#include <fstream>
#include <limits>
#include <mutex>
#include <new>
#include <sstream>
#include <unordered_map>
#include <unordered_set>
#include <utility>

namespace tools3000::capture {

namespace {

constexpr const wchar_t* kSessionDirName = L"pins";
constexpr const wchar_t* kSessionFileName = L"session.json";
constexpr int kMinVisibleClampPx = 48;
constexpr int kMinSafeWindowDimPx = 16;
constexpr size_t kRestoreCountUnset = (std::numeric_limits<size_t>::max)();

std::string sanitizePinId(std::string_view raw) {
    std::string out;
    out.reserve((std::min)(raw.size(), static_cast<size_t>(48)));
    for (char ch : raw) {
        if ((ch >= 'a' && ch <= 'z') || (ch >= '0' && ch <= '9') || ch == '_') {
            out.push_back(ch);
        } else if (ch >= 'A' && ch <= 'Z') {
            out.push_back(static_cast<char>(ch - 'A' + 'a'));
        }
        if (out.size() >= 48) {
            break;
        }
    }
    if (out.empty()) {
        return PinSessionStore::generatePinId();
    }
    return out;
}

bool isRegularNonSymlinkFile(const std::filesystem::path& path, uint64_t* outSize = nullptr) noexcept {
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

bool readFileBytesBounded(const std::filesystem::path& path,
                          uint64_t maxBytes,
                          std::vector<uint8_t>& outBytes) {
    outBytes.clear();
    uint64_t fileSize = 0;
    if (!isRegularNonSymlinkFile(path, &fileSize) || fileSize == 0 || fileSize > maxBytes) {
        return false;
    }
    std::ifstream ifs(path, std::ios::binary);
    if (!ifs) {
        return false;
    }
    outBytes.resize(static_cast<size_t>(fileSize));
    if (!ifs.read(reinterpret_cast<char*>(outBytes.data()), static_cast<std::streamsize>(fileSize))) {
        outBytes.clear();
        return false;
    }
    return true;
}

bool pathsReferToSameFile(const std::filesystem::path& a, const std::filesystem::path& b) noexcept {
    if (a.empty() || b.empty()) return false;
    std::error_code ec;
    if (std::filesystem::equivalent(a, b, ec) && !ec) {
        return true;
    }
    const std::wstring la = tools3000::core::WinUtils::toLower(a.lexically_normal().wstring());
    const std::wstring lb = tools3000::core::WinUtils::toLower(b.lexically_normal().wstring());
    return !la.empty() && la == lb;
}

cv::Mat normalizeCanonicalPinImage(const PinSessionItem& item) {
    cv::Mat canonical;
    if (item.needsPixelNormalization) {
        if (item.grayscale && !item.rawColorBackup.empty()) {
            canonical = item.rawColorBackup.clone();
        } else if (!item.image.empty()) {
            canonical = item.image.clone();
        }
        if (item.inverted && !canonical.empty()) {
            if (canonical.channels() == 4) {
                std::vector<cv::Mat> chs;
                cv::split(canonical, chs);
                chs[0] = 255 - chs[0];
                chs[1] = 255 - chs[1];
                chs[2] = 255 - chs[2];
                cv::merge(chs, canonical);
            } else if (canonical.channels() == 3) {
                canonical = cv::Scalar(255, 255, 255) - canonical;
            }
        }
    } else if (!item.image.empty()) {
        canonical = item.image;
    }
    return canonical;
}

bool isStaleTempArtifactName(std::wstring_view lowerName) noexcept {
    const bool hasTmpSuffix = lowerName.size() > 4 &&
                              lowerName.compare(lowerName.size() - 4, 4, L".tmp") == 0;
    if (!hasTmpSuffix) {
        return false;
    }
    return lowerName.starts_with(L"session.json.") || lowerName.starts_with(L"pin_");
}

void cleanupOrphanMediaFiles(const std::filesystem::path& sessionDir,
                             const std::unordered_set<std::wstring>& keptLowerNames) {
    std::error_code ec;
    if (!std::filesystem::is_directory(sessionDir, ec) || ec) {
        return;
    }
    for (const auto& dirEntry : std::filesystem::directory_iterator(sessionDir, ec)) {
        if (ec) break;
        const auto entryPath = dirEntry.path();
        const auto st = std::filesystem::symlink_status(entryPath, ec);
        if (ec || st.type() != std::filesystem::file_type::regular) {
            ec.clear();
            continue;
        }
        const std::wstring fname = entryPath.filename().wstring();
        const std::wstring lowerName = tools3000::core::WinUtils::toLower(fname);
        if (lowerName == kSessionFileName) {
            continue;
        }
        const std::string utf8Name = tools3000::core::WinUtils::wstringToUtf8(fname);
        const bool isManagedMedia = PinSessionStore::isSafeMediaFileName(utf8Name);
        if ((isManagedMedia && keptLowerNames.find(lowerName) == keptLowerNames.end()) ||
            isStaleTempArtifactName(lowerName)) {
            std::filesystem::remove(entryPath, ec);
            ec.clear();
        }
    }
}

BOOL CALLBACK enumMonitorWorkAreaProc(HMONITOR hMon, HDC, LPRECT, LPARAM lParam) {
    auto* ctx = reinterpret_cast<std::pair<std::vector<RECT>*, RECT*>*>(lParam);
    if (!ctx || !ctx->first) return TRUE;
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    if (GetMonitorInfoW(hMon, &mi) &&
        mi.rcWork.right > mi.rcWork.left &&
        mi.rcWork.bottom > mi.rcWork.top) {
        ctx->first->push_back(mi.rcWork);
        if ((mi.dwFlags & MONITORINFOF_PRIMARY) != 0 && ctx->second) {
            *ctx->second = mi.rcWork;
        }
    }
    return TRUE;
}

int64_t squaredDistanceToRectCenter(const RECT& a, const RECT& b) noexcept {
    const int64_t ax = (static_cast<int64_t>(a.left) + static_cast<int64_t>(a.right)) / 2;
    const int64_t ay = (static_cast<int64_t>(a.top) + static_cast<int64_t>(a.bottom)) / 2;
    const int64_t bx = (static_cast<int64_t>(b.left) + static_cast<int64_t>(b.right)) / 2;
    const int64_t by = (static_cast<int64_t>(b.top) + static_cast<int64_t>(b.bottom)) / 2;
    const int64_t dx = ax - bx;
    const int64_t dy = ay - by;
    return dx * dx + dy * dy;
}

bool hasSufficientOverlap(const RECT& target, const RECT& work, int minVisW, int minVisH) noexcept {
    const LONG interL = (std::max)(target.left, work.left);
    const LONG interT = (std::max)(target.top, work.top);
    const LONG interR = (std::min)(target.right, work.right);
    const LONG interB = (std::min)(target.bottom, work.bottom);
    return (interR - interL) >= minVisW && (interB - interT) >= minVisH;
}

struct CachedMediaRecord {
    std::filesystem::path dir;
    PinSessionContentKey key;
    std::string mediaFile;
    uint32_t revision = 1;
};

struct PendingWriteBatch {
    PinSessionSnapshot snapshot;
    std::filesystem::path targetDir;
    bool isCrashCheckpoint = false;
    uint64_t epoch = 0;
};

} // namespace

// ─────────────────────────────────────────────────────────────────────────────
// Coordinator（独立堆分配，配合线程池模块引用计数杜绝 DLL 卸载 UAF 与死锁）
// ─────────────────────────────────────────────────────────────────────────────

struct PinSessionStore::Coordinator {
    struct ThreadPoolTaskPayload {
        std::shared_ptr<Coordinator> coord;
        HMODULE pinnedModule = nullptr;
        uint64_t expectedEpoch = 0;
    };

    struct RestoreTaskPayload {
        std::shared_ptr<Coordinator> coord;
        HMODULE pinnedModule = nullptr;
        uint64_t expectedEpoch = 0;
        std::filesystem::path sourceDir;
        bool fromCrashRecovery = false;
        bool cleanupCrashDirAfterLoad = false;
    };

    struct ScopedAsyncCount {
        std::shared_ptr<Coordinator> coord;
        explicit ScopedAsyncCount(std::shared_ptr<Coordinator> c) noexcept : coord(std::move(c)) {
            if (coord) {
                coord->activeAsyncCallbacks.fetch_add(1, std::memory_order_acq_rel);
            }
        }
        ~ScopedAsyncCount() noexcept {
            if (coord) {
                if (coord->activeAsyncCallbacks.fetch_sub(1, std::memory_order_acq_rel) == 1) {
                    std::lock_guard<std::mutex> lock(coord->idleMutex);
                    coord->idleCv.notify_all();
                }
            }
        }
    };

    static HMODULE pinCurrentModuleForCallback(const void* fnAddr) noexcept {
        HMODULE hMod = nullptr;
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
            reinterpret_cast<LPCWSTR>(fnAddr),
            &hMod);
        return hMod;
    }

    static void triggerScheduleSave(const std::shared_ptr<Coordinator>& coord) {
        if (!coord) return;
        if (coord->shuttingDown.load(std::memory_order_acquire) ||
            coord->restoring.load(std::memory_order_acquire)) {
            return;
        }
        if (!coord->isAllowedByTestModeGate()) {
            return;
        }

        std::lock_guard<std::mutex> lock(coord->stateMutex);
        if (coord->shuttingDown.load(std::memory_order_acquire) ||
            !coord->hooks.captureSnapshot) {
            return;
        }
        if (!coord->debounceTimer) {
            coord->debounceTimer = CreateThreadpoolTimer(
                &Coordinator::debounceTimerCallback, coord.get(), nullptr);
            if (!coord->debounceTimer) {
                return;
            }
        }

        // 相对时间（负数，单位 100ns）：600ms 后触发，期间重复缩放/移动自动顺延合并防密集刷盘
        const int64_t rel100ns = -static_cast<int64_t>(PinSessionStore::kDebounceDelayMs) * 10000LL;
        FILETIME dueTime{};
        dueTime.dwLowDateTime = static_cast<DWORD>(static_cast<uint64_t>(rel100ns) & 0xFFFFFFFFULL);
        dueTime.dwHighDateTime = static_cast<DWORD>(static_cast<uint64_t>(rel100ns) >> 32);
        SetThreadpoolTimer(coord->debounceTimer, &dueTime, 0, 50);
    }

    static VOID CALLBACK debounceTimerCallback(PTP_CALLBACK_INSTANCE, PVOID context, PTP_TIMER) {
        auto* coord = static_cast<Coordinator*>(context);
        if (!coord) return;
        if (coord->shuttingDown.load(std::memory_order_acquire) ||
            coord->restoring.load(std::memory_order_acquire)) {
            return;
        }
        if (!coord->isAllowedByTestModeGate()) {
            return;
        }

        std::function<PinSessionSnapshot()> captureFn;
        std::function<void(std::function<void()>)> postFn;
        std::shared_ptr<Coordinator> selfRef;
        {
            std::lock_guard<std::mutex> lock(coord->stateMutex);
            if (coord->shuttingDown.load(std::memory_order_acquire) ||
                coord->restoring.load(std::memory_order_acquire)) {
                return;
            }
            captureFn = coord->hooks.captureSnapshot;
            postFn = coord->hooks.postToUiThread;
            selfRef = coord->weakSelf.lock();
        }
        if (!captureFn || !selfRef) {
            return;
        }

        const uint64_t expectedEpoch = selfRef->epoch.load(std::memory_order_acquire);
        auto runCaptureAndEnqueue = [selfRef, captureFn = std::move(captureFn), expectedEpoch]() mutable {
            ScopedAsyncCount guard(selfRef);
            if (selfRef->shuttingDown.load(std::memory_order_acquire) ||
                selfRef->restoring.load(std::memory_order_acquire) ||
                selfRef->epoch.load(std::memory_order_acquire) != expectedEpoch) {
                return;
            }

            const bool startupRestore = selfRef->isStartupRestoreActive();
            const auto baseDir = selfRef->resolveDir();
            const auto targetDir = startupRestore
                ? baseDir
                : PinSessionStore::resolveCrashRecoveryDir(baseDir);

            struct CaptureDirGuard {
                std::shared_ptr<Coordinator> c;
                CaptureDirGuard(std::shared_ptr<Coordinator> coordRef, const std::filesystem::path& dir)
                    : c(std::move(coordRef)) {
                    if (c) {
                        std::lock_guard<std::mutex> lk(c->stateMutex);
                        c->activeCaptureTargetDir = dir;
                    }
                }
                ~CaptureDirGuard() noexcept {
                    if (c) {
                        std::lock_guard<std::mutex> lk(c->stateMutex);
                        c->activeCaptureTargetDir.clear();
                    }
                }
            } captureDirGuard(selfRef, targetDir);

            PinSessionSnapshot snap;
            try {
                snap = captureFn();
            } catch (const std::exception& ex) {
                LOG_WARN("PinSessionStore: capture snapshot threw exception: {}", ex.what());
                return;
            } catch (...) {
                LOG_WARN("PinSessionStore: capture snapshot threw unknown exception");
                return;
            }
            enqueueWriteSnapshot(
                selfRef,
                PendingWriteBatch{std::move(snap), targetDir, !startupRestore, expectedEpoch});
        };

        if (postFn) {
            selfRef->activeAsyncCallbacks.fetch_add(1, std::memory_order_acq_rel);
            try {
                postFn([selfRef, fn = std::move(runCaptureAndEnqueue)]() mutable {
                    struct ReleaseAdded {
                        std::shared_ptr<Coordinator> c;
                        ~ReleaseAdded() noexcept {
                            if (c && c->activeAsyncCallbacks.fetch_sub(1, std::memory_order_acq_rel) == 1) {
                                std::lock_guard<std::mutex> lk(c->idleMutex);
                                c->idleCv.notify_all();
                            }
                        }
                    } rel{selfRef};
                    fn();
                });
            } catch (...) {
                if (selfRef->activeAsyncCallbacks.fetch_sub(1, std::memory_order_acq_rel) == 1) {
                    std::lock_guard<std::mutex> lk(selfRef->idleMutex);
                    selfRef->idleCv.notify_all();
                }
            }
        } else {
            auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
            if (dispatcher.isInitialized() && !dispatcher.isOwnerThread()) {
                selfRef->activeAsyncCallbacks.fetch_add(1, std::memory_order_acq_rel);
                const bool posted = dispatcher.post([selfRef, fn = std::move(runCaptureAndEnqueue)]() mutable {
                    struct ReleaseAdded {
                        std::shared_ptr<Coordinator> c;
                        ~ReleaseAdded() noexcept {
                            if (c && c->activeAsyncCallbacks.fetch_sub(1, std::memory_order_acq_rel) == 1) {
                                std::lock_guard<std::mutex> lk(c->idleMutex);
                                c->idleCv.notify_all();
                            }
                        }
                    } rel{selfRef};
                    fn();
                });
                if (!posted) {
                    if (selfRef->activeAsyncCallbacks.fetch_sub(1, std::memory_order_acq_rel) == 1) {
                        std::lock_guard<std::mutex> lk(selfRef->idleMutex);
                        selfRef->idleCv.notify_all();
                    }
                }
            } else {
                runCaptureAndEnqueue();
            }
        }
    }

    static void syncCachedMediaAfterSave(const std::shared_ptr<Coordinator>& coord,
                                         const std::filesystem::path& savedDir,
                                         const PinSessionSnapshot& snap) {
        if (!coord) return;
        std::unordered_map<std::string, CachedMediaRecord> nextCache;
        std::unordered_map<std::string, std::filesystem::path> nextGifFallbacks;
        nextCache.reserve(snap.items.size());
        for (const auto& item : snap.items) {
            if (!item.id.empty() &&
                PinSessionStore::isSafeMediaFileName(item.mediaFile) &&
                item.mediaFile.size() >= 4 &&
                item.mediaFile.compare(item.mediaFile.size() - 4, 4, ".gif") == 0 &&
                !savedDir.empty()) {
                nextGifFallbacks[item.id] =
                    savedDir / tools3000::core::WinUtils::utf8ToWstring(item.mediaFile);
            }
            if (!item.hasContentKey || item.id.empty() ||
                !PinSessionStore::isSafeMediaFileName(item.mediaFile)) {
                continue;
            }
            nextCache[item.id] = CachedMediaRecord{
                savedDir,
                item.contentKey,
                item.mediaFile,
                (item.contentRevision == 0) ? 1u : item.contentRevision
            };
        }
        std::lock_guard<std::mutex> lock(coord->stateMutex);
        coord->cachedMedia = std::move(nextCache);
        coord->fallbackGifPaths = std::move(nextGifFallbacks);
    }

    static void applyFallbackGifPathsIfNeeded(const std::shared_ptr<Coordinator>& coord,
                                              PinSessionSnapshot& snap) {
        if (!coord || snap.items.empty()) return;
        std::unordered_map<std::string, std::filesystem::path> fallbackSnapshot;
        {
            std::lock_guard<std::mutex> lock(coord->stateMutex);
            if (coord->fallbackGifPaths.empty()) return;
            fallbackSnapshot = coord->fallbackGifPaths;
        }
        for (auto& item : snap.items) {
            if (item.kind != PinSessionItemKind::Gif || !item.gifBytes.empty() || item.id.empty()) {
                continue;
            }
            const bool curMissing = item.gifSourcePath.empty() ||
                !isRegularNonSymlinkFile(std::filesystem::path(item.gifSourcePath));
            if (!curMissing) continue;
            const auto it = fallbackSnapshot.find(item.id);
            if (it != fallbackSnapshot.end() && isRegularNonSymlinkFile(it->second)) {
                item.gifSourcePath = it->second.wstring();
            }
        }
    }

    static void writeBatchWithIoLock(const std::shared_ptr<Coordinator>& coord,
                                     PendingWriteBatch& batch) {
        if (!coord) return;
        std::lock_guard<std::mutex> ioLock(coord->ioMutex);
        if (coord->shuttingDown.load(std::memory_order_acquire) ||
            coord->epoch.load(std::memory_order_acquire) != batch.epoch) {
            return;
        }
        const auto baseDir = coord->resolveDir();
        const auto crashDir = PinSessionStore::resolveCrashRecoveryDir(baseDir);

        if (batch.isCrashCheckpoint) {
            if (batch.snapshot.items.empty()) {
                (void)PinSessionStore::clearDirectoryContentsSafe(crashDir);
                syncCachedMediaAfterSave(coord, batch.targetDir, batch.snapshot);
                if (coord->clearBaseAfterCrashSave.exchange(false, std::memory_order_acq_rel)) {
                    (void)PinSessionStore::saveSessionToDirectory(baseDir, PinSessionSnapshot{}, false);
                }
                return;
            }
            applyFallbackGifPathsIfNeeded(coord, batch.snapshot);
            if (PinSessionStore::saveSessionToDirectory(batch.targetDir, batch.snapshot, /*allowMediaReuse=*/true)) {
                syncCachedMediaAfterSave(coord, batch.targetDir, batch.snapshot);
                if (coord->clearBaseAfterCrashSave.exchange(false, std::memory_order_acq_rel)) {
                    (void)PinSessionStore::saveSessionToDirectory(baseDir, PinSessionSnapshot{}, false);
                }
            }
            return;
        }

        applyFallbackGifPathsIfNeeded(coord, batch.snapshot);
        if (PinSessionStore::saveSessionToDirectory(batch.targetDir, batch.snapshot, /*allowMediaReuse=*/true)) {
            syncCachedMediaAfterSave(coord, batch.targetDir, batch.snapshot);
            (void)PinSessionStore::clearDirectoryContentsSafe(crashDir);
        }
    }

    static void enqueueWriteSnapshot(const std::shared_ptr<Coordinator>& coord,
                                     PendingWriteBatch&& batch) {
        if (!coord || coord->shuttingDown.load(std::memory_order_acquire)) {
            return;
        }
        const uint64_t expectedEpoch = batch.epoch;
        bool shouldLaunchWriter = false;
        {
            std::lock_guard<std::mutex> lock(coord->queueMutex);
            if (coord->shuttingDown.load(std::memory_order_acquire) ||
                coord->epoch.load(std::memory_order_acquire) != expectedEpoch) {
                return;
            }
            coord->pendingWrite = std::move(batch);
            if (!coord->writerActive) {
                coord->writerActive = true;
                shouldLaunchWriter = true;
            }
        }
        if (!shouldLaunchWriter) {
            return;
        }

        HMODULE hMod = pinCurrentModuleForCallback(reinterpret_cast<const void*>(&writerThreadPoolCallback));
        auto* payload = new (std::nothrow) ThreadPoolTaskPayload{coord, hMod, expectedEpoch};
        coord->activeAsyncCallbacks.fetch_add(1, std::memory_order_acq_rel);
        if (!payload || !TrySubmitThreadpoolCallback(&writerThreadPoolCallback, payload, nullptr)) {
            delete payload;
            if (hMod) {
                FreeLibrary(hMod);
            }
            std::optional<PendingWriteBatch> fallback;
            {
                std::lock_guard<std::mutex> lock(coord->queueMutex);
                fallback = std::move(coord->pendingWrite);
                coord->pendingWrite.reset();
                coord->writerActive = false;
            }
            if (fallback.has_value()) {
                writeBatchWithIoLock(coord, *fallback);
            }
            if (coord->activeAsyncCallbacks.fetch_sub(1, std::memory_order_acq_rel) == 1) {
                std::lock_guard<std::mutex> lk(coord->idleMutex);
                coord->idleCv.notify_all();
            }
        }
    }

    static VOID CALLBACK writerThreadPoolCallback(PTP_CALLBACK_INSTANCE instance, PVOID context) {
        auto* payload = static_cast<ThreadPoolTaskPayload*>(context);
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
            ~ReleaseOnExit() noexcept {
                if (c && c->activeAsyncCallbacks.fetch_sub(1, std::memory_order_acq_rel) == 1) {
                    std::lock_guard<std::mutex> lk(c->idleMutex);
                    c->idleCv.notify_all();
                }
            }
        } rel{coord};

        tools3000::core::ScopedBackgroundIoPriority bgIo;
        while (true) {
            std::optional<PendingWriteBatch> nextBatch;
            {
                std::lock_guard<std::mutex> lock(coord->queueMutex);
                if (!coord->pendingWrite.has_value()) {
                    coord->writerActive = false;
                    break;
                }
                nextBatch = std::move(coord->pendingWrite);
                coord->pendingWrite.reset();
            }
            if (!nextBatch.has_value()) {
                continue;
            }
            if (coord->shuttingDown.load(std::memory_order_acquire) ||
                coord->epoch.load(std::memory_order_acquire) != nextBatch->epoch) {
                continue;
            }
            try {
                writeBatchWithIoLock(coord, *nextBatch);
            } catch (const std::exception& ex) {
                LOG_WARN("PinSessionStore: async write failed: {}", ex.what());
            } catch (...) {
                LOG_WARN("PinSessionStore: async write threw unknown exception");
            }
        }
    }

    static VOID CALLBACK restoreThreadPoolCallback(PTP_CALLBACK_INSTANCE instance, PVOID context) {
        auto* payload = static_cast<RestoreTaskPayload*>(context);
        if (!payload) return;
        HMODULE hMod = payload->pinnedModule;
        auto coord = std::move(payload->coord);
        const uint64_t expectedEpoch = payload->expectedEpoch;
        std::filesystem::path sourceDir = std::move(payload->sourceDir);
        const bool fromCrashRecovery = payload->fromCrashRecovery;
        const bool cleanupCrashDirAfterLoad = payload->cleanupCrashDirAfterLoad;
        delete payload;

        if (hMod && instance) {
            FreeLibraryWhenCallbackReturns(instance, hMod);
        }
        if (!coord) return;

        struct ReleaseOnExit {
            std::shared_ptr<Coordinator> c;
            ~ReleaseOnExit() noexcept {
                if (c && c->activeAsyncCallbacks.fetch_sub(1, std::memory_order_acq_rel) == 1) {
                    std::lock_guard<std::mutex> lk(c->idleMutex);
                    c->idleCv.notify_all();
                }
            }
        } rel{coord};

        tools3000::core::ScopedBackgroundIoPriority bgIo;
        if (coord->shuttingDown.load(std::memory_order_acquire) ||
            coord->epoch.load(std::memory_order_acquire) != expectedEpoch) {
            coord->restorePending.store(false, std::memory_order_release);
            return;
        }

        std::optional<PinSessionSnapshot> loaded;
        try {
            std::lock_guard<std::mutex> ioLock(coord->ioMutex);
            loaded = PinSessionStore::loadSessionFromDirectory(sourceDir, /*decodeMedia=*/true);
            if (cleanupCrashDirAfterLoad) {
                const auto crashDir = PinSessionStore::resolveCrashRecoveryDir(coord->resolveDir());
                (void)PinSessionStore::clearDirectoryContentsSafe(crashDir);
            }
            if (fromCrashRecovery && (!loaded.has_value() || loaded->items.empty())) {
                (void)PinSessionStore::clearDirectoryContentsSafe(sourceDir);
            }
        } catch (const std::exception& ex) {
            LOG_WARN("PinSessionStore: async restore load failed: {}", ex.what());
        } catch (...) {
            LOG_WARN("PinSessionStore: async restore load threw unknown exception");
        }

        if (!loaded.has_value() || loaded->items.empty() ||
            coord->shuttingDown.load(std::memory_order_acquire) ||
            coord->epoch.load(std::memory_order_acquire) != expectedEpoch) {
            coord->restorePending.store(false, std::memory_order_release);
            return;
        }

        std::function<void(PinSessionSnapshot&&)> applyFn;
        std::function<void(size_t, bool)> onCompletedFn;
        std::function<void(std::function<void()>)> postFn;
        {
            std::lock_guard<std::mutex> lock(coord->stateMutex);
            applyFn = coord->hooks.applyRestoredSession;
            onCompletedFn = coord->hooks.onRestoreCompleted;
            postFn = coord->hooks.postToUiThread;
        }
        if (!applyFn) {
            coord->restorePending.store(false, std::memory_order_release);
            return;
        }

        auto sharedSnap = std::make_shared<PinSessionSnapshot>(std::move(*loaded));
        auto applyOnUi = [coord,
                          applyFn = std::move(applyFn),
                          onCompletedFn = std::move(onCompletedFn),
                          sharedSnap,
                          sourceDir = std::move(sourceDir),
                          fromCrashRecovery,
                          expectedEpoch]() mutable {
            if (coord->shuttingDown.load(std::memory_order_acquire) ||
                coord->epoch.load(std::memory_order_acquire) != expectedEpoch) {
                coord->restorePending.store(false, std::memory_order_release);
                return;
            }
            const size_t candidateCount = sharedSnap->items.size();
            coord->lastAppliedRestoreCount.store(kRestoreCountUnset, std::memory_order_release);
            bool applySucceeded = false;
            {
                struct RestoreGuard {
                    Coordinator* c;
                    RestoreGuard(Coordinator* ptr, const std::filesystem::path& dir) noexcept : c(ptr) {
                        if (c) {
                            {
                                std::lock_guard<std::mutex> lk(c->stateMutex);
                                c->activeRestoreSourceDir = dir;
                            }
                            c->restoring.store(true, std::memory_order_release);
                        }
                    }
                    ~RestoreGuard() noexcept {
                        if (c) {
                            c->restoring.store(false, std::memory_order_release);
                            c->restorePending.store(false, std::memory_order_release);
                            std::lock_guard<std::mutex> lk(c->stateMutex);
                            c->activeRestoreSourceDir.clear();
                        }
                    }
                } rGuard(coord.get(), sourceDir);

                try {
                    applyFn(std::move(*sharedSnap));
                    applySucceeded = true;
                } catch (const std::exception& ex) {
                    LOG_WARN("PinSessionStore: apply restored session threw exception: {}", ex.what());
                } catch (...) {
                    LOG_WARN("PinSessionStore: apply restored session threw unknown exception");
                }
            }

            if (!applySucceeded ||
                coord->shuttingDown.load(std::memory_order_acquire) ||
                coord->epoch.load(std::memory_order_acquire) != expectedEpoch) {
                return;
            }

            const size_t reported = coord->lastAppliedRestoreCount.load(std::memory_order_acquire);
            const size_t effectiveRecovered = (reported != kRestoreCountUnset) ? reported : candidateCount;
            if (fromCrashRecovery && effectiveRecovered > 0) {
                LOG_INFO("PinSessionStore: recovered {} pin(s) from crash-recovery checkpoint; scheduling fresh checkpoint",
                         effectiveRecovered);
                triggerScheduleSave(coord);
            }
            if (onCompletedFn && effectiveRecovered > 0) {
                try {
                    onCompletedFn(effectiveRecovered, fromCrashRecovery);
                } catch (const std::exception& ex) {
                    LOG_WARN("PinSessionStore: onRestoreCompleted callback threw exception: {}", ex.what());
                } catch (...) {
                    LOG_WARN("PinSessionStore: onRestoreCompleted callback threw unknown exception");
                }
            }
        };

        if (postFn) {
            coord->activeAsyncCallbacks.fetch_add(1, std::memory_order_acq_rel);
            try {
                postFn([coord, fn = std::move(applyOnUi)]() mutable {
                    struct ReleasePost {
                        std::shared_ptr<Coordinator> c;
                        ~ReleasePost() noexcept {
                            if (c && c->activeAsyncCallbacks.fetch_sub(1, std::memory_order_acq_rel) == 1) {
                                std::lock_guard<std::mutex> lk(c->idleMutex);
                                c->idleCv.notify_all();
                            }
                        }
                    } rp{coord};
                    fn();
                });
            } catch (...) {
                coord->restorePending.store(false, std::memory_order_release);
                if (coord->activeAsyncCallbacks.fetch_sub(1, std::memory_order_acq_rel) == 1) {
                    std::lock_guard<std::mutex> lk(coord->idleMutex);
                    coord->idleCv.notify_all();
                }
            }
            return;
        }

        auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
        if (dispatcher.isInitialized()) {
            coord->activeAsyncCallbacks.fetch_add(1, std::memory_order_acq_rel);
            const bool posted = dispatcher.post([coord, fn = std::move(applyOnUi)]() mutable {
                struct ReleasePost {
                    std::shared_ptr<Coordinator> c;
                    ~ReleasePost() noexcept {
                        if (c && c->activeAsyncCallbacks.fetch_sub(1, std::memory_order_acq_rel) == 1) {
                            std::lock_guard<std::mutex> lk(c->idleMutex);
                            c->idleCv.notify_all();
                        }
                    }
                } rp{coord};
                fn();
            });
            if (!posted) {
                coord->restorePending.store(false, std::memory_order_release);
                if (coord->activeAsyncCallbacks.fetch_sub(1, std::memory_order_acq_rel) == 1) {
                    std::lock_guard<std::mutex> lk(coord->idleMutex);
                    coord->idleCv.notify_all();
                }
            }
        } else {
            applyOnUi();
        }
    }

    bool isAllowedByTestModeGate() const noexcept {
        return bypassTestModeGate || !PinSessionStore::isAutomatedTestSession();
    }

    bool isStartupRestoreActive() const noexcept {
        const int ov = startupRestoreOverride.load(std::memory_order_acquire);
        if (ov == 0) return false;
        if (ov == 1) return true;
        return PinSessionStore::isStartupRestoreEnabled();
    }

    std::filesystem::path resolveDir() const {
        return customSessionDir.empty() ? PinSessionStore::resolveDefaultSessionDir() : customSessionDir;
    }

    std::filesystem::path resolveActiveWriteDir() const {
        const auto baseDir = resolveDir();
        return isStartupRestoreActive()
            ? baseDir
            : PinSessionStore::resolveCrashRecoveryDir(baseDir);
    }

    std::filesystem::path customSessionDir;
    bool bypassTestModeGate = false;
    std::weak_ptr<Coordinator> weakSelf;

    mutable std::mutex stateMutex;
    std::mutex queueMutex;
    std::mutex ioMutex;
    std::mutex idleMutex;
    std::condition_variable idleCv;

    PinSessionHooks hooks;
    PTP_TIMER debounceTimer = nullptr;
    std::optional<PendingWriteBatch> pendingWrite;
    bool writerActive = false;

    std::unordered_map<std::string, CachedMediaRecord> cachedMedia;
    std::unordered_map<std::string, std::filesystem::path> fallbackGifPaths;
    std::filesystem::path activeCaptureTargetDir;
    std::filesystem::path activeRestoreSourceDir;

    std::atomic<int> startupRestoreOverride{-1};
    std::atomic<bool> clearBaseAfterCrashSave{false};
    std::atomic<size_t> lastAppliedRestoreCount{kRestoreCountUnset};
    std::atomic<bool> shuttingDown{false};
    std::atomic<bool> restoring{false};
    std::atomic<bool> restorePending{false};
    std::atomic<uint64_t> epoch{1};
    std::atomic<int> activeAsyncCallbacks{0};
};

// ─────────────────────────────────────────────────────────────────────────────
// 构造 / 析构 / 单例
// ─────────────────────────────────────────────────────────────────────────────

PinSessionStore& PinSessionStore::instance() {
    static PinSessionStore s_store;
    return s_store;
}

PinSessionStore::PinSessionStore(std::filesystem::path customSessionDir, bool bypassTestModeGate)
    : m_coord(std::make_shared<Coordinator>()) {
    m_coord->customSessionDir = std::move(customSessionDir);
    m_coord->bypassTestModeGate = bypassTestModeGate;
    m_coord->weakSelf = m_coord;
}

PinSessionStore::~PinSessionStore() {
    if (this == &instance()) {
        tools3000::core::ProcessShutdownCoordinator::instance().unregisterFastFlushCallback("PinSessionStore");
    }
    if (!m_coord) return;
    m_coord->shuttingDown.store(true, std::memory_order_release);
    m_coord->epoch.fetch_add(1, std::memory_order_acq_rel);
    PTP_TIMER timerToClose = nullptr;
    {
        std::lock_guard<std::mutex> lock(m_coord->stateMutex);
        timerToClose = std::exchange(m_coord->debounceTimer, nullptr);
        m_coord->hooks = {};
    }
    if (timerToClose) {
        SetThreadpoolTimer(timerToClose, nullptr, 0, 0);
        WaitForThreadpoolTimerCallbacks(timerToClose, TRUE);
        CloseThreadpoolTimer(timerToClose);
    }
    waitForAsyncCallbacks(2000);
}

// ─────────────────────────────────────────────────────────────────────────────
// 静态纯函数与持久化 I/O
// ─────────────────────────────────────────────────────────────────────────────

std::filesystem::path PinSessionStore::resolveDefaultSessionDir() {
    return tools3000::core::WinUtils::getAppDataDirectory() / kSessionDirName;
}

std::filesystem::path PinSessionStore::resolveCrashRecoveryDir(
    const std::filesystem::path& baseSessionDir) {
    if (baseSessionDir.empty()) {
        return {};
    }
    return baseSessionDir / kCrashRecoverySubDirName;
}

bool PinSessionStore::clearDirectoryContentsSafe(const std::filesystem::path& dir) {
    if (dir.empty()) {
        return false;
    }
    std::error_code ec;
    const auto dirStatus = std::filesystem::symlink_status(dir, ec);
    if (dirStatus.type() == std::filesystem::file_type::not_found) {
        return true;
    }
    if (ec) {
        return false;
    }
    if (dirStatus.type() != std::filesystem::file_type::directory) {
        return false;
    }
    if (tools3000::common::pathContainsReparsePoint(dir.wstring())) {
        LOG_WARN("PinSessionStore: refusing to clear directory containing reparse point");
        return false;
    }

    bool allRemoved = true;
    bool hasNonManagedEntries = false;
    for (const auto& entry : std::filesystem::directory_iterator(dir, ec)) {
        if (ec) {
            allRemoved = false;
            break;
        }
        const auto entryPath = entry.path();
        const auto st = std::filesystem::symlink_status(entryPath, ec);
        if (ec || st.type() != std::filesystem::file_type::regular) {
            ec.clear();
            hasNonManagedEntries = true;
            continue;
        }
        const std::wstring fname = entryPath.filename().wstring();
        const std::wstring lowerName = tools3000::core::WinUtils::toLower(fname);
        const std::string utf8Name = tools3000::core::WinUtils::wstringToUtf8(fname);
        const bool isManagedFile = (lowerName == kSessionFileName) ||
                                   isSafeMediaFileName(utf8Name) ||
                                   isStaleTempArtifactName(lowerName);
        if (!isManagedFile) {
            hasNonManagedEntries = true;
            continue;
        }
        std::filesystem::remove(entryPath, ec);
        if (ec) {
            allRemoved = false;
            ec.clear();
        }
    }

    if (allRemoved && !hasNonManagedEntries) {
        std::filesystem::remove(dir, ec);
        ec.clear();
    }
    return allRemoved;
}

std::string PinSessionStore::generatePinId() {
    static std::atomic<uint64_t> s_seq{1};
    const uint64_t nowMs = static_cast<uint64_t>(
        std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::system_clock::now().time_since_epoch()).count());
    const uint64_t seq = s_seq.fetch_add(1, std::memory_order_relaxed);
    std::ostringstream oss;
    oss << "p_" << std::hex << nowMs << '_' << std::dec << seq;
    return oss.str();
}

bool PinSessionStore::isSafeMediaFileName(std::string_view fileName) noexcept {
    constexpr std::string_view kPrefix = "pin_";
    constexpr std::string_view kPng = ".png";
    constexpr std::string_view kGif = ".gif";
    if (fileName.size() <= kPrefix.size() + 4 || fileName.size() > 128) {
        return false;
    }
    if (fileName.compare(0, kPrefix.size(), kPrefix) != 0) {
        return false;
    }
    const bool endsPng = fileName.compare(fileName.size() - kPng.size(), kPng.size(), kPng) == 0;
    const bool endsGif = fileName.compare(fileName.size() - kGif.size(), kGif.size(), kGif) == 0;
    if (!endsPng && !endsGif) {
        return false;
    }
    const std::string_view stem = fileName.substr(kPrefix.size(), fileName.size() - kPrefix.size() - 4);
    if (stem.empty()) {
        return false;
    }
    for (char ch : stem) {
        const bool ok = (ch >= 'a' && ch <= 'z') ||
                        (ch >= '0' && ch <= '9') ||
                        ch == '_' || ch == '-';
        if (!ok) {
            return false;
        }
    }
    return true;
}

std::string PinSessionStore::buildMediaFileName(std::string_view pinId,
                                                uint32_t revision,
                                                PinSessionItemKind kind) {
    const std::string safeId = sanitizePinId(pinId);
    const uint32_t safeRev = (revision == 0) ? 1u : revision;
    const char* ext = (kind == PinSessionItemKind::Gif) ? ".gif" : ".png";
    return "pin_" + safeId + "_v" + std::to_string(safeRev) + ext;
}

const char* PinSessionStore::kindToString(PinSessionItemKind kind) noexcept {
    switch (kind) {
        case PinSessionItemKind::Text: return "text";
        case PinSessionItemKind::Gif: return "gif";
        case PinSessionItemKind::Image:
        default: return "image";
    }
}

PinSessionItemKind PinSessionStore::parseKind(std::string_view raw) noexcept {
    if (raw == "text") return PinSessionItemKind::Text;
    if (raw == "gif") return PinSessionItemKind::Gif;
    return PinSessionItemKind::Image;
}

bool PinSessionStore::isAutomatedTestSession() noexcept {
    wchar_t buf[16]{};
    const DWORD len = GetEnvironmentVariableW(
        L"TOOLS3000_TEST_MODE", buf, static_cast<DWORD>(std::size(buf)));
    return len > 0 && std::wstring_view(buf, len) == L"1";
}

bool PinSessionStore::isStartupRestoreEnabled() noexcept {
    return tools3000::core::ConfigManager::instance().get<bool>(
        "/capture/restorePinsOnStartup", true);
}

std::vector<RECT> PinSessionStore::enumerateMonitorWorkAreas(RECT& outPrimaryWorkArea) {
    std::vector<RECT> areas;
    RECT primary{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &primary, 0);
    if (primary.right <= primary.left || primary.bottom <= primary.top) {
        primary = RECT{0, 0, (std::max)(640, GetSystemMetrics(SM_CXSCREEN)),
                       (std::max)(480, GetSystemMetrics(SM_CYSCREEN))};
    }

    std::pair<std::vector<RECT>*, RECT*> ctx{&areas, &primary};
    EnumDisplayMonitors(nullptr, nullptr, &enumMonitorWorkAreaProc, reinterpret_cast<LPARAM>(&ctx));
    if (areas.empty()) {
        areas.push_back(primary);
    }
    outPrimaryWorkArea = primary;
    return areas;
}

RECT PinSessionStore::clampRectToAvailableMonitors(const RECT& rawRect,
                                                   const std::vector<RECT>& monitorWorkAreas,
                                                   const RECT& primaryWorkArea) noexcept {
    const int safeW = (std::max)(kMinSafeWindowDimPx, static_cast<int>(rawRect.right - rawRect.left));
    const int safeH = (std::max)(kMinSafeWindowDimPx, static_cast<int>(rawRect.bottom - rawRect.top));
    const RECT normalized{rawRect.left, rawRect.top, rawRect.left + safeW, rawRect.top + safeH};

    const int minVisW = (std::min)(kMinVisibleClampPx, safeW);
    const int minVisH = (std::min)(kMinVisibleClampPx, safeH);

    // 1. 只要在任意当前连接的显示器工作区内拥有足够的可拖拽可见面积，即精确保留原位置
    for (const auto& work : monitorWorkAreas) {
        if (work.right <= work.left || work.bottom <= work.top) continue;
        if (hasSufficientOverlap(normalized, work, minVisW, minVisH)) {
            return normalized;
        }
    }

    // 2. 原显示器已断开或窗口彻底漂移至屏外：选择距离原中心点最近的合法工作区（无列表时回退主屏）
    const RECT* bestWork = nullptr;
    int64_t bestDist = (std::numeric_limits<int64_t>::max)();
    for (const auto& work : monitorWorkAreas) {
        if (work.right <= work.left || work.bottom <= work.top) continue;
        const int64_t dist = squaredDistanceToRectCenter(normalized, work);
        if (!bestWork || dist < bestDist) {
            bestDist = dist;
            bestWork = &work;
        }
    }
    const RECT fallbackWork = (primaryWorkArea.right > primaryWorkArea.left &&
                               primaryWorkArea.bottom > primaryWorkArea.top)
        ? primaryWorkArea
        : RECT{0, 0, 1920, 1040};
    const RECT& targetWork = bestWork ? *bestWork : fallbackWork;
    const int workW = (std::max)(1, static_cast<int>(targetWork.right - targetWork.left));
    const int workH = (std::max)(1, static_cast<int>(targetWork.bottom - targetWork.top));

    const int clampedX = (safeW >= workW)
        ? static_cast<int>(targetWork.left)
        : std::clamp(static_cast<int>(normalized.left),
                     static_cast<int>(targetWork.left),
                     static_cast<int>(targetWork.right) - safeW);
    const int clampedY = (safeH >= workH)
        ? static_cast<int>(targetWork.top)
        : std::clamp(static_cast<int>(normalized.top),
                     static_cast<int>(targetWork.top),
                     static_cast<int>(targetWork.bottom) - safeH);

    return RECT{clampedX, clampedY, clampedX + safeW, clampedY + safeH};
}

bool PinSessionStore::saveSessionToDirectory(const std::filesystem::path& sessionDir,
                                             const PinSessionSnapshot& snapshot,
                                             bool allowMediaReuse) {
    if (sessionDir.empty()) {
        return false;
    }
    if (!tools3000::common::ensureDirectorySafeNoReparse(sessionDir.wstring())) {
        LOG_WARN("PinSessionStore: failed to create safe session directory");
        return false;
    }

    nlohmann::json itemsJson = nlohmann::json::array();
    std::unordered_set<std::wstring> keptLowerFiles;

    // 超过 kMaxPersistedPins 时保留末尾（最近/Z 序靠上）的贴图
    const size_t startIdx = (snapshot.items.size() > kMaxPersistedPins)
        ? (snapshot.items.size() - kMaxPersistedPins)
        : 0u;

    for (size_t i = startIdx; i < snapshot.items.size(); ++i) {
        const auto& srcItem = snapshot.items[i];
        const std::string safeId = sanitizePinId(srcItem.id);
        const uint32_t safeRev = (srcItem.contentRevision == 0) ? 1u : srcItem.contentRevision;
        PinSessionItemKind effectiveKind = srcItem.kind;

        std::string mediaFile = srcItem.mediaFile;
        if (!isSafeMediaFileName(mediaFile)) {
            mediaFile = buildMediaFileName(safeId, safeRev, effectiveKind);
        }

        const auto resolveTargetPath = [&](const std::string& fileName) {
            return sessionDir / tools3000::core::WinUtils::utf8ToWstring(fileName);
        };

        bool mediaReady = false;

        if (effectiveKind == PinSessionItemKind::Gif) {
            if (!isSafeMediaFileName(mediaFile) || mediaFile.size() < 4 ||
                mediaFile.compare(mediaFile.size() - 4, 4, ".gif") != 0) {
                mediaFile = buildMediaFileName(safeId, safeRev, PinSessionItemKind::Gif);
            }
            const auto gifTargetPath = resolveTargetPath(mediaFile);

            if (!srcItem.gifBytes.empty() && srcItem.gifBytes.size() <= kMaxMediaFileBytes) {
                mediaReady = tools3000::common::atomicWriteBinaryFileWithFlush(
                    gifTargetPath.wstring(), srcItem.gifBytes.data(), srcItem.gifBytes.size(), true);
            } else if (!srcItem.gifSourcePath.empty()) {
                const std::filesystem::path srcGifPath(srcItem.gifSourcePath);
                if (pathsReferToSameFile(srcGifPath, gifTargetPath)) {
                    uint64_t existingSz = 0;
                    mediaReady = isRegularNonSymlinkFile(gifTargetPath, &existingSz) &&
                                 existingSz > 0 && existingSz <= kMaxMediaFileBytes;
                } else {
                    std::vector<uint8_t> rawGif;
                    if (readFileBytesBounded(srcGifPath, kMaxMediaFileBytes, rawGif)) {
                        mediaReady = tools3000::common::atomicWriteBinaryFileWithFlush(
                            gifTargetPath.wstring(), rawGif.data(), rawGif.size(), true);
                    }
                }
            } else if (allowMediaReuse) {
                uint64_t existingSz = 0;
                mediaReady = isRegularNonSymlinkFile(gifTargetPath, &existingSz) &&
                             existingSz > 0 && existingSz <= kMaxMediaFileBytes;
            }

            // 若原始 GIF 不可用但仍持有首帧像素，温和降级为静态无损 PNG 避免整张贴图丢失
            if (!mediaReady && (!srcItem.image.empty() || !srcItem.encodedPngBytes.empty())) {
                effectiveKind = PinSessionItemKind::Image;
                mediaFile = buildMediaFileName(safeId, safeRev, PinSessionItemKind::Image);
            }
        }

        if (effectiveKind != PinSessionItemKind::Gif) {
            if (!isSafeMediaFileName(mediaFile) || mediaFile.size() < 4 ||
                mediaFile.compare(mediaFile.size() - 4, 4, ".png") != 0) {
                mediaFile = buildMediaFileName(safeId, safeRev, effectiveKind);
            }
            const auto pngTargetPath = resolveTargetPath(mediaFile);

            if (!srcItem.encodedPngBytes.empty() && srcItem.encodedPngBytes.size() <= kMaxMediaFileBytes) {
                mediaReady = tools3000::common::atomicWriteBinaryFileWithFlush(
                    pngTargetPath.wstring(), srcItem.encodedPngBytes.data(),
                    srcItem.encodedPngBytes.size(), true);
            } else if (!srcItem.image.empty() || (srcItem.needsPixelNormalization && !srcItem.rawColorBackup.empty())) {
                const cv::Mat canonical = normalizeCanonicalPinImage(srcItem);
                if (!canonical.empty()) {
                    std::vector<uint8_t> encoded;
                    try {
                        if (cv::imencode(".png", canonical, encoded, {cv::IMWRITE_PNG_COMPRESSION, 1}) &&
                            !encoded.empty() && encoded.size() <= kMaxMediaFileBytes) {
                            mediaReady = tools3000::common::atomicWriteBinaryFileWithFlush(
                                pngTargetPath.wstring(), encoded.data(), encoded.size(), true);
                        }
                    } catch (const cv::Exception& ex) {
                        LOG_WARN("PinSessionStore: PNG encode failed for pin {}: {}", safeId, ex.what());
                    }
                }
            } else if (allowMediaReuse) {
                uint64_t existingSz = 0;
                mediaReady = isRegularNonSymlinkFile(pngTargetPath, &existingSz) &&
                             existingSz > 0 && existingSz <= kMaxMediaFileBytes;
            }
        }

        // 纯文本贴图即使媒体编码失败也可凭借 textContentUtf8 兜底保留
        const bool hasTextFallback = (effectiveKind == PinSessionItemKind::Text && !srcItem.textContentUtf8.empty());
        if (!mediaReady && !hasTextFallback) {
            continue;
        }
        if (mediaReady) {
            keptLowerFiles.insert(tools3000::core::WinUtils::toLower(
                tools3000::core::WinUtils::utf8ToWstring(mediaFile)));
        } else {
            mediaFile.clear();
        }

        const int normGroup = PinGroupPalette::normalizeGroupId(srcItem.groupId);
        const float safeScale = std::clamp(srcItem.scale, 0.1f, 5.0f);
        const float safeOpacity = std::clamp(srcItem.opacity, 0.1f, 1.0f);

        nlohmann::json itemJson = {
            {"id", safeId},
            {"kind", kindToString(effectiveKind)},
            {"mediaFile", mediaFile},
            {"contentRevision", safeRev},
            {"x", srcItem.x},
            {"y", srcItem.y},
            {"width", srcItem.width},
            {"height", srcItem.height},
            {"origWidth", srcItem.origWidth},
            {"origHeight", srcItem.origHeight},
            {"scale", safeScale},
            {"opacity", safeOpacity},
            {"groupId", normGroup},
            {"collapsed", srcItem.collapsed},
            {"clickThrough", srcItem.clickThrough},
            {"alwaysOnTop", srcItem.alwaysOnTop},
            {"shadowEnabled", srcItem.shadowEnabled},
            {"inverted", srcItem.inverted},
            {"grayscale", srcItem.grayscale},
            {"gifPlaying", srcItem.gifPlaying},
            {"cardCornerRadius", (std::max)(0.0f, srcItem.cardCornerRadius)}
        };
        if (srcItem.borderEnabled.has_value()) {
            itemJson["borderEnabled"] = *srcItem.borderEnabled;
        }
        if (!srcItem.textContentUtf8.empty()) {
            itemJson["textContent"] = tools3000::core::WinUtils::sanitizeUtf8(srcItem.textContentUtf8);
        }
        if (!srcItem.ocrScriptMode.empty()) {
            itemJson["ocrScriptMode"] = tools3000::core::WinUtils::sanitizeUtf8(srcItem.ocrScriptMode);
        }
        if (!srcItem.noteUtf8.empty()) {
            itemJson["note"] = tools3000::core::WinUtils::sanitizeUtf8(srcItem.noteUtf8);
        }
        if (srcItem.sourceClipboardItemId > 0) {
            itemJson["sourceClipboardItemId"] = srcItem.sourceClipboardItemId;
        }
        if (!srcItem.imageContentHash.empty()) {
            itemJson["imageContentHash"] = tools3000::core::WinUtils::sanitizeUtf8(srcItem.imageContentHash);
        }
        if (srcItem.hasUnfoldedRect &&
            srcItem.unfoldedRect.right > srcItem.unfoldedRect.left &&
            srcItem.unfoldedRect.bottom > srcItem.unfoldedRect.top) {
            itemJson["unfoldedRect"] = {
                {"x", static_cast<int>(srcItem.unfoldedRect.left)},
                {"y", static_cast<int>(srcItem.unfoldedRect.top)},
                {"width", static_cast<int>(srcItem.unfoldedRect.right - srcItem.unfoldedRect.left)},
                {"height", static_cast<int>(srcItem.unfoldedRect.bottom - srcItem.unfoldedRect.top)}
            };
        }
        itemsJson.push_back(std::move(itemJson));
    }

    nlohmann::json createdGroupsJson = nlohmann::json::array();
    std::unordered_set<int> dedupGroups;
    for (int gid : snapshot.createdGroups) {
        const int norm = PinGroupPalette::normalizeGroupId(gid);
        if (norm >= PinGroupConstants::kMinGroupId && dedupGroups.insert(norm).second) {
            createdGroupsJson.push_back(norm);
        }
    }

    const int normFilter = PinGroupPalette::normalizeFilter(snapshot.activeGroupFilter);
    nlohmann::json root = {
        {"schemaVersion", kSchemaVersion},
        {"activeGroupFilter", itemsJson.empty() ? PinGroupConstants::kFilterAllGroups : normFilter},
        {"allHidden", itemsJson.empty() ? false : snapshot.allHidden},
        {"createdGroups", itemsJson.empty() ? nlohmann::json::array() : std::move(createdGroupsJson)},
        {"items", std::move(itemsJson)}
    };

    const std::string serialized = root.dump();
    const auto sessionPath = sessionDir / kSessionFileName;
    if (!tools3000::common::atomicWriteFileWithFlush(sessionPath.wstring(), serialized)) {
        LOG_WARN("PinSessionStore: atomic write of session.json failed");
        return false;
    }

    // 仅在 session.json 原子落盘成功后清理孤儿 pin_* 媒体与残留临时文件
    cleanupOrphanMediaFiles(sessionDir, keptLowerFiles);
    LOG_INFO("PinSessionStore: saved {} pin(s) to session", root["items"].size());
    return true;
}

bool PinSessionStore::hasNonEmptySessionOnDisk(const std::filesystem::path& sessionDir) {
    if (sessionDir.empty()) return false;
    const auto sessionPath = sessionDir / kSessionFileName;
    uint64_t sz = 0;
    if (!isRegularNonSymlinkFile(sessionPath, &sz) || sz < 2 || sz > 8ULL * 1024ULL * 1024ULL) {
        return false;
    }
    std::ifstream ifs(sessionPath, std::ios::binary);
    if (!ifs) return false;
    std::ostringstream oss;
    oss << ifs.rdbuf();
    try {
        const auto root = nlohmann::json::parse(oss.str());
        if (!root.is_object() || !root.contains("items") || !root["items"].is_array()) {
            return false;
        }
        return !root["items"].empty();
    } catch (...) {
        return false;
    }
}

std::optional<PinSessionSnapshot> PinSessionStore::loadSessionFromDirectory(
    const std::filesystem::path& sessionDir,
    bool decodeMedia) {
    if (sessionDir.empty()) {
        return std::nullopt;
    }
    const auto sessionPath = sessionDir / kSessionFileName;
    uint64_t fileSize = 0;
    if (!isRegularNonSymlinkFile(sessionPath, &fileSize) || fileSize == 0 ||
        fileSize > 8ULL * 1024ULL * 1024ULL) {
        return std::nullopt;
    }

    std::string rawJson;
    {
        std::ifstream ifs(sessionPath, std::ios::binary);
        if (!ifs) return std::nullopt;
        std::ostringstream oss;
        oss << ifs.rdbuf();
        rawJson = oss.str();
    }
    if (rawJson.empty()) {
        return std::nullopt;
    }

    nlohmann::json root;
    try {
        root = nlohmann::json::parse(rawJson);
    } catch (const std::exception& ex) {
        LOG_WARN("PinSessionStore: corrupt session.json ignored: {}", ex.what());
        return std::nullopt;
    }

    if (!root.is_object() || !root.contains("items") || !root["items"].is_array()) {
        return std::nullopt;
    }

    PinSessionSnapshot result;
    result.schemaVersion = root.value("schemaVersion", kSchemaVersion);
    result.activeGroupFilter = PinGroupPalette::normalizeFilter(
        root.value("activeGroupFilter", PinGroupConstants::kFilterAllGroups));
    result.allHidden = root.value("allHidden", false);

    if (root.contains("createdGroups") && root["createdGroups"].is_array()) {
        std::unordered_set<int> seen;
        for (const auto& gVal : root["createdGroups"]) {
            if (!gVal.is_number_integer()) continue;
            const int norm = PinGroupPalette::normalizeGroupId(gVal.get<int>());
            if (norm >= PinGroupConstants::kMinGroupId && seen.insert(norm).second) {
                result.createdGroups.push_back(norm);
            }
        }
    }

    const auto& itemsArr = root["items"];
    result.items.reserve((std::min)(itemsArr.size(), kMaxPersistedPins));

    for (const auto& entry : itemsArr) {
        if (result.items.size() >= kMaxPersistedPins) break;
        if (!entry.is_object()) continue;

        PinSessionItem item;
        item.id = sanitizePinId(entry.value("id", std::string{}));
        item.kind = parseKind(entry.value("kind", std::string{"image"}));
        item.mediaFile = entry.value("mediaFile", std::string{});
        item.contentRevision = (std::max)(1u, entry.value("contentRevision", 1u));
        item.x = entry.value("x", 0);
        item.y = entry.value("y", 0);
        item.width = entry.value("width", 0);
        item.height = entry.value("height", 0);
        item.origWidth = entry.value("origWidth", 0);
        item.origHeight = entry.value("origHeight", 0);
        item.scale = std::clamp(entry.value("scale", 1.0f), 0.1f, 5.0f);
        item.opacity = std::clamp(entry.value("opacity", 1.0f), 0.1f, 1.0f);
        item.groupId = PinGroupPalette::normalizeGroupId(entry.value("groupId", 0));
        item.collapsed = entry.value("collapsed", false);
        item.clickThrough = entry.value("clickThrough", false);
        item.alwaysOnTop = entry.value("alwaysOnTop", true);
        item.shadowEnabled = entry.value("shadowEnabled", true);
        if (entry.contains("borderEnabled") && entry["borderEnabled"].is_boolean()) {
            item.borderEnabled = entry["borderEnabled"].get<bool>();
        }
        item.inverted = entry.value("inverted", false);
        item.grayscale = entry.value("grayscale", false);
        item.gifPlaying = entry.value("gifPlaying", true);
        item.cardCornerRadius = (std::max)(0.0f, entry.value("cardCornerRadius", 0.0f));
        item.textContentUtf8 = entry.value("textContent", std::string{});
        item.ocrScriptMode = entry.value("ocrScriptMode", std::string{});
        item.noteUtf8 = entry.value("note", std::string{});
        item.sourceClipboardItemId = entry.value("sourceClipboardItemId", static_cast<uint64_t>(0));
        item.imageContentHash = entry.value("imageContentHash", std::string{});

        if (entry.contains("unfoldedRect") && entry["unfoldedRect"].is_object()) {
            const auto& ur = entry["unfoldedRect"];
            const int ux = ur.value("x", item.x);
            const int uy = ur.value("y", item.y);
            const int uw = ur.value("width", 0);
            const int uh = ur.value("height", 0);
            if (uw > 0 && uh > 0) {
                item.hasUnfoldedRect = true;
                item.unfoldedRect = RECT{ux, uy, ux + uw, uy + uh};
            }
        }

        if (!item.mediaFile.empty() && !isSafeMediaFileName(item.mediaFile)) {
            item.mediaFile.clear();
        }

        if (decodeMedia) {
            bool mediaLoaded = false;
            if (!item.mediaFile.empty()) {
                const auto mediaPath = sessionDir / tools3000::core::WinUtils::utf8ToWstring(item.mediaFile);
                if (item.kind == PinSessionItemKind::Gif) {
                    if (readFileBytesBounded(mediaPath, kMaxMediaFileBytes, item.gifBytes)) {
                        item.gifSourcePath = mediaPath.wstring();
                        auto decodedOpt = PinGifDecoder::decodeGifFile(item.gifSourcePath);
                        if (decodedOpt.has_value() && decodedOpt->isValid()) {
                            item.decodedGifFrames = std::move(decodedOpt->frames);
                            item.decodedGifDelaysMs = std::move(decodedOpt->delaysMs);
                            item.image = item.decodedGifFrames[0];
                            if (item.origWidth <= 0) item.origWidth = item.image.cols;
                            if (item.origHeight <= 0) item.origHeight = item.image.rows;
                            mediaLoaded = true;
                        } else {
                            // 兼容最小合成 GIF 或无 WIC 场景：仍保留原始字节流供回退校验
                            item.gifSourcePath = mediaPath.wstring();
                        }
                    }
                } else {
                    std::vector<uint8_t> bytes;
                    if (readFileBytesBounded(mediaPath, kMaxMediaFileBytes, bytes)) {
                        try {
                            item.image = cv::imdecode(bytes, cv::IMREAD_UNCHANGED);
                        } catch (const cv::Exception& ex) {
                            LOG_WARN("PinSessionStore: PNG decode failed for {}: {}", item.mediaFile, ex.what());
                            item.image.release();
                        }
                        if (!item.image.empty()) {
                            if (item.origWidth <= 0) item.origWidth = item.image.cols;
                            if (item.origHeight <= 0) item.origHeight = item.image.rows;
                            mediaLoaded = true;
                        }
                    }
                }
            }

            const bool hasTextFallback = (item.kind == PinSessionItemKind::Text && !item.textContentUtf8.empty());
            const bool hasRawGifFallback = (item.kind == PinSessionItemKind::Gif && !item.gifBytes.empty());
            if (!mediaLoaded && !hasTextFallback && !hasRawGifFallback) {
                continue;
            }
        }

        result.items.push_back(std::move(item));
    }

    return result;
}

// ─────────────────────────────────────────────────────────────────────────────
// 运行期防抖保存 / 异步恢复 / 停机同步刷盘
// ─────────────────────────────────────────────────────────────────────────────

std::filesystem::path PinSessionStore::effectiveSessionDir() const {
    return m_coord ? m_coord->resolveDir() : resolveDefaultSessionDir();
}

void PinSessionStore::initialize(PinSessionHooks hooks) {
    if (!m_coord) return;
    m_coord->shuttingDown.store(false, std::memory_order_release);
    m_coord->restoring.store(false, std::memory_order_release);
    m_coord->restorePending.store(false, std::memory_order_release);
    m_coord->clearBaseAfterCrashSave.store(false, std::memory_order_release);
    m_coord->lastAppliedRestoreCount.store(kRestoreCountUnset, std::memory_order_release);
    m_coord->epoch.fetch_add(1, std::memory_order_acq_rel);
    {
        std::lock_guard<std::mutex> lock(m_coord->stateMutex);
        m_coord->hooks = std::move(hooks);
        m_coord->cachedMedia.clear();
        m_coord->fallbackGifPaths.clear();
        m_coord->activeCaptureTargetDir.clear();
        m_coord->activeRestoreSourceDir.clear();
    }
    {
        std::lock_guard<std::mutex> qlock(m_coord->queueMutex);
        m_coord->pendingWrite.reset();
    }
    if (this == &instance()) {
        tools3000::core::ProcessShutdownCoordinator::instance().registerFastFlushCallback(
            "PinSessionStore", []() { PinSessionStore::instance().flushSyncAndBeginShutdown(); });
    }
}

std::optional<std::pair<std::string, uint32_t>> PinSessionStore::lookupCachedPersistedMedia(
    const std::string& pinId,
    const PinSessionContentKey& key) const {
    if (!m_coord || pinId.empty()) return std::nullopt;
    const auto fallbackWriteDir = m_coord->resolveActiveWriteDir();
    std::filesystem::path targetDir;
    std::string mediaFile;
    uint32_t revision = 1;
    {
        std::lock_guard<std::mutex> lock(m_coord->stateMutex);
        targetDir = !m_coord->activeCaptureTargetDir.empty()
            ? m_coord->activeCaptureTargetDir
            : fallbackWriteDir;
        const auto it = m_coord->cachedMedia.find(pinId);
        if (it == m_coord->cachedMedia.end() || it->second.key != key ||
            it->second.dir != targetDir ||
            !isSafeMediaFileName(it->second.mediaFile)) {
            return std::nullopt;
        }
        mediaFile = it->second.mediaFile;
        revision = it->second.revision;
    }
    const auto mediaPath = targetDir /
        tools3000::core::WinUtils::utf8ToWstring(mediaFile);
    uint64_t sz = 0;
    if (!isRegularNonSymlinkFile(mediaPath, &sz) || sz == 0) {
        return std::nullopt;
    }
    return std::make_pair(std::move(mediaFile), revision);
}

void PinSessionStore::recordCachedPersistedMedia(const std::string& pinId,
                                                 const PinSessionContentKey& key,
                                                 const std::string& mediaFile,
                                                 uint32_t revision) {
    if (!m_coord || pinId.empty() || !isSafeMediaFileName(mediaFile)) return;
    const auto fallbackWriteDir = m_coord->resolveActiveWriteDir();
    std::lock_guard<std::mutex> lock(m_coord->stateMutex);
    const auto dir = !m_coord->activeRestoreSourceDir.empty()
        ? m_coord->activeRestoreSourceDir
        : fallbackWriteDir;
    m_coord->cachedMedia[pinId] = CachedMediaRecord{
        dir, key, mediaFile, (revision == 0) ? 1u : revision};
    if (!dir.empty() && mediaFile.size() >= 4 &&
        mediaFile.compare(mediaFile.size() - 4, 4, ".gif") == 0) {
        m_coord->fallbackGifPaths[pinId] =
            dir / tools3000::core::WinUtils::utf8ToWstring(mediaFile);
    }
}

void PinSessionStore::scheduleSave() {
    Coordinator::triggerScheduleSave(m_coord);
}

void PinSessionStore::onStartupRestoreSettingChanged(bool enabled) {
    if (!m_coord) return;
    if (m_coord->shuttingDown.load(std::memory_order_acquire)) {
        return;
    }
    if (!m_coord->isAllowedByTestModeGate()) {
        return;
    }

    {
        std::lock_guard<std::mutex> lock(m_coord->stateMutex);
        for (const auto& [pinId, rec] : m_coord->cachedMedia) {
            if (!rec.dir.empty() && rec.mediaFile.size() >= 4 &&
                rec.mediaFile.compare(rec.mediaFile.size() - 4, 4, ".gif") == 0) {
                m_coord->fallbackGifPaths[pinId] =
                    rec.dir / tools3000::core::WinUtils::utf8ToWstring(rec.mediaFile);
            }
        }
        m_coord->cachedMedia.clear();
    }

    if (enabled) {
        m_coord->clearBaseAfterCrashSave.store(false, std::memory_order_release);
        LOG_INFO("PinSessionStore: startup restore enabled; scheduling migration save to session directory");
    } else {
        m_coord->clearBaseAfterCrashSave.store(true, std::memory_order_release);
        LOG_INFO("PinSessionStore: startup restore disabled; scheduling hot crash-recovery checkpoint");
    }

    if (!m_coord->restoring.load(std::memory_order_acquire)) {
        Coordinator::triggerScheduleSave(m_coord);
    }
}

void PinSessionStore::noteAppliedRestoreCount(size_t restoredCount) noexcept {
    if (m_coord) {
        m_coord->lastAppliedRestoreCount.store(restoredCount, std::memory_order_release);
    }
}

void PinSessionStore::setStartupRestoreEnabledOverrideForTest(std::optional<bool> enabledOverride) noexcept {
    if (!m_coord) return;
    const int encoded = enabledOverride.has_value() ? (*enabledOverride ? 1 : 0) : -1;
    m_coord->startupRestoreOverride.store(encoded, std::memory_order_release);
}

bool PinSessionStore::startAsyncRestoreIfEnabled(bool previousSessionUnclean) {
    if (!m_coord) return false;
    if (m_coord->shuttingDown.load(std::memory_order_acquire)) {
        return false;
    }
    if (!m_coord->isAllowedByTestModeGate()) {
        LOG_INFO("PinSessionStore: skipping startup restore in automated test session");
        return false;
    }

    const auto baseDir = m_coord->resolveDir();
    const auto crashDir = resolveCrashRecoveryDir(baseDir);
    const bool startupRestoreEnabled = m_coord->isStartupRestoreActive();

    std::filesystem::path restoreSourceDir;
    bool fromCrashRecovery = false;
    bool cleanupCrashDirAfterLoad = false;

    if (startupRestoreEnabled) {
        if (hasNonEmptySessionOnDisk(baseDir)) {
            restoreSourceDir = baseDir;
            fromCrashRecovery = false;
            cleanupCrashDirAfterLoad = true;
        } else if (previousSessionUnclean && hasNonEmptySessionOnDisk(crashDir)) {
            restoreSourceDir = crashDir;
            fromCrashRecovery = true;
            cleanupCrashDirAfterLoad = false;
        } else {
            std::lock_guard<std::mutex> ioLock(m_coord->ioMutex);
            (void)clearDirectoryContentsSafe(crashDir);
            return false;
        }
    } else if (previousSessionUnclean) {
        if (hasNonEmptySessionOnDisk(crashDir)) {
            restoreSourceDir = crashDir;
            fromCrashRecovery = true;
            cleanupCrashDirAfterLoad = false;
        } else {
            std::lock_guard<std::mutex> ioLock(m_coord->ioMutex);
            (void)clearDirectoryContentsSafe(crashDir);
            LOG_INFO("PinSessionStore: unclean previous session detected, no crash-recovery checkpoint found");
            return false;
        }
    } else {
        {
            std::lock_guard<std::mutex> ioLock(m_coord->ioMutex);
            (void)clearDirectoryContentsSafe(crashDir);
        }
        LOG_INFO("PinSessionStore: startup pin restore disabled on clean startup; cleaned orphan crash-recovery checkpoint");
        return false;
    }

    const uint64_t expectedEpoch = m_coord->epoch.load(std::memory_order_acquire);
    m_coord->restorePending.store(true, std::memory_order_release);

    HMODULE hMod = Coordinator::pinCurrentModuleForCallback(
        reinterpret_cast<const void*>(&Coordinator::restoreThreadPoolCallback));
    auto* payload = new (std::nothrow) Coordinator::RestoreTaskPayload{
        m_coord,
        hMod,
        expectedEpoch,
        std::move(restoreSourceDir),
        fromCrashRecovery,
        cleanupCrashDirAfterLoad
    };
    m_coord->activeAsyncCallbacks.fetch_add(1, std::memory_order_acq_rel);
    if (!payload || !TrySubmitThreadpoolCallback(&Coordinator::restoreThreadPoolCallback, payload, nullptr)) {
        delete payload;
        if (hMod) {
            FreeLibrary(hMod);
        }
        m_coord->restorePending.store(false, std::memory_order_release);
        if (m_coord->activeAsyncCallbacks.fetch_sub(1, std::memory_order_acq_rel) == 1) {
            std::lock_guard<std::mutex> lk(m_coord->idleMutex);
            m_coord->idleCv.notify_all();
        }
        LOG_WARN("PinSessionStore: failed to submit async restore callback");
        return false;
    }
    LOG_INFO("PinSessionStore: scheduled async pin session restore (fromCrashRecovery={})",
             fromCrashRecovery ? "true" : "false");
    return true;
}

void PinSessionStore::flushSyncAndBeginShutdown() {
    if (this == &instance()) {
        tools3000::core::ProcessShutdownCoordinator::instance().unregisterFastFlushCallback("PinSessionStore");
    }
    if (!m_coord) return;

    // 1. 第一时间拉起 shuttingDown 守卫并递增 epoch，立即阻断后续 closeAll()/异步任务反写覆盖
    m_coord->shuttingDown.store(true, std::memory_order_release);
    m_coord->epoch.fetch_add(1, std::memory_order_acq_rel);
    m_coord->clearBaseAfterCrashSave.store(false, std::memory_order_release);

    // 2. 在锁外安全取消并等待在途防抖定时器回调彻底结束，杜绝 ABBA 死锁
    PTP_TIMER timerToClose = nullptr;
    std::function<PinSessionSnapshot()> captureFn;
    {
        std::lock_guard<std::mutex> lock(m_coord->stateMutex);
        timerToClose = std::exchange(m_coord->debounceTimer, nullptr);
        captureFn = std::move(m_coord->hooks.captureSnapshot);
        m_coord->hooks = {};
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

    // 3. 在关闭任何 PinWindow 之前按当前持久化模式收尾：
    //    - 开启启动恢复：执行唯一一次同步终极刷盘至主目录，并清扫陈旧 crash_recovery/
    //    - 关闭启动恢复：安全清空 crash_recovery/ 确保正常优雅退出后下次启动桌面完全干净
    const bool allowedByEnv = m_coord->isAllowedByTestModeGate();
    const bool startupRestoreEnabled = m_coord->isStartupRestoreActive();
    const auto baseDir = m_coord->resolveDir();
    const auto crashDir = resolveCrashRecoveryDir(baseDir);

    if (allowedByEnv && startupRestoreEnabled) {
        if (captureFn) {
            try {
                PinSessionSnapshot finalSnap;
                {
                    struct ShutdownCaptureDirGuard {
                        std::shared_ptr<Coordinator> c;
                        ShutdownCaptureDirGuard(std::shared_ptr<Coordinator> coordRef, const std::filesystem::path& dir)
                            : c(std::move(coordRef)) {
                            if (c) {
                                std::lock_guard<std::mutex> lk(c->stateMutex);
                                c->activeCaptureTargetDir = dir;
                            }
                        }
                        ~ShutdownCaptureDirGuard() noexcept {
                            if (c) {
                                std::lock_guard<std::mutex> lk(c->stateMutex);
                                c->activeCaptureTargetDir.clear();
                            }
                        }
                    } capGuard(m_coord, baseDir);
                    finalSnap = captureFn();
                }

                const bool skipOverwriteBecauseRestoreNotFinished =
                    m_coord->restorePending.load(std::memory_order_acquire) && finalSnap.items.empty();
                if (!skipOverwriteBecauseRestoreNotFinished) {
                    Coordinator::applyFallbackGifPathsIfNeeded(m_coord, finalSnap);
                    std::lock_guard<std::mutex> ioLock(m_coord->ioMutex);
                    if (saveSessionToDirectory(baseDir, finalSnap, /*allowMediaReuse=*/true)) {
                        Coordinator::syncCachedMediaAfterSave(m_coord, baseDir, finalSnap);
                    }
                    (void)clearDirectoryContentsSafe(crashDir);
                } else {
                    LOG_INFO("PinSessionStore: preserving persisted session on early shutdown before restore completed");
                }
            } catch (const std::exception& ex) {
                LOG_WARN("PinSessionStore: final sync flush failed: {}", ex.what());
            } catch (...) {
                LOG_WARN("PinSessionStore: final sync flush caught unknown exception");
            }
        } else {
            std::lock_guard<std::mutex> ioLock(m_coord->ioMutex);
            (void)clearDirectoryContentsSafe(crashDir);
        }
    } else if (allowedByEnv && !startupRestoreEnabled) {
        {
            std::lock_guard<std::mutex> ioLock(m_coord->ioMutex);
            (void)clearDirectoryContentsSafe(crashDir);
        }
        {
            std::lock_guard<std::mutex> lock(m_coord->stateMutex);
            m_coord->cachedMedia.clear();
            m_coord->fallbackGifPaths.clear();
        }
        LOG_INFO("PinSessionStore: cleared crash-recovery checkpoint on clean shutdown");
    }

    // 4. 等待所有已提交的后台线程池任务彻底退出，防止 DLL 卸载 UAF
    waitForAsyncCallbacks(3000);
}

bool PinSessionStore::isShuttingDown() const noexcept {
    return m_coord && m_coord->shuttingDown.load(std::memory_order_acquire);
}

bool PinSessionStore::isRestoring() const noexcept {
    return m_coord && m_coord->restoring.load(std::memory_order_acquire);
}

void PinSessionStore::waitForAsyncCallbacks(uint32_t timeoutMs) noexcept {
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
