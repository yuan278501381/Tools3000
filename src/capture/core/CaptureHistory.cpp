// ─────────────────────────────────────────────────────────────────────────────
// CaptureHistory.cpp — 截图历史记录管理器实现
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/CaptureHistory.h"
#include "core/logger/Logger.h"
#include "core/utils/TraceId.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/WinUtils.h"

#include <opencv2/imgcodecs.hpp>
#include <opencv2/imgproc.hpp>
#include <windows.h>
#include <algorithm>
#include <atomic>
#include <chrono>
#include <filesystem>
#include <fstream>
#include <iomanip>
#include <new>
#include <sstream>
#include <unordered_set>
#include <nlohmann/json.hpp>

namespace tools3000::capture {

namespace {

size_t computeResidentEntryBytes(const HistoryEntry& e) noexcept {
    // PNG 或磁盘保存了原图时，历史条目的 image 为空。
    const auto pixelBytes = [](const cv::Mat& mat) -> size_t {
        return mat.empty() ? 0 : mat.total() * mat.elemSize();
    };
    return e.compressedPng.size() + pixelBytes(e.image) + pixelBytes(e.thumbnail);
}

bool hasReadableBackingFile(const std::string& filePathUtf8) noexcept {
    if (filePathUtf8.empty()) return false;
    std::error_code ec;
    const auto diskPath = tools3000::core::WinUtils::utf8ToPath(filePathUtf8);
    if (!std::filesystem::is_regular_file(diskPath, ec) || ec) {
        return false;
    }
    const auto sz = std::filesystem::file_size(diskPath, ec);
    return !ec && sz > 24u && sz <= (128ull * 1024ull * 1024ull);
}

cv::Mat decodeImageFromDiskPathUtf8(const std::string& filePathUtf8) {
    if (filePathUtf8.empty()) return {};
    std::error_code ec;
    const auto diskPath = tools3000::core::WinUtils::utf8ToPath(filePathUtf8);
    const auto sz = std::filesystem::file_size(diskPath, ec);
    if (ec || sz == 0 || sz > (128ull * 1024ull * 1024ull)) {
        return {};
    }
    std::ifstream ifs(diskPath, std::ios::binary);
    if (!ifs) return {};
    std::vector<uint8_t> bytes(static_cast<size_t>(sz));
    if (!ifs.read(reinterpret_cast<char*>(bytes.data()), static_cast<std::streamsize>(sz))) {
        return {};
    }
    try {
        return cv::imdecode(bytes, cv::IMREAD_UNCHANGED);
    } catch (const cv::Exception&) {
        return {};
    }
}

HistoryEntry materializeEntryCopy(const HistoryEntry& stored) {
    HistoryEntry out;
    out.id = stored.id;
    out.thumbnail = stored.thumbnail;
    out.region = stored.region;
    out.imageWidth = stored.imageWidth;
    out.imageHeight = stored.imageHeight;
    out.contentFingerprint = stored.contentFingerprint;
    out.timestamp = stored.timestamp;
    out.filePath = stored.filePath;
    out.cacheFilePath = stored.cacheFilePath;
    out.sourceApp = stored.sourceApp;
    out.windowTitle = stored.windowTitle;
    out.starred = stored.starred;
    if (!stored.image.empty()) {
        out.image = stored.image.clone();
    } else if (!stored.compressedPng.empty()) {
        out.image = cv::imdecode(stored.compressedPng, cv::IMREAD_UNCHANGED);
    } else if (!stored.filePath.empty() && hasReadableBackingFile(stored.filePath)) {
        out.image = decodeImageFromDiskPathUtf8(stored.filePath);
    } else if (!stored.cacheFilePath.empty()) {
        out.image = decodeImageFromDiskPathUtf8(stored.cacheFilePath);
    }
    if (!out.image.empty()) {
        if (out.imageWidth <= 0) out.imageWidth = out.image.cols;
        if (out.imageHeight <= 0) out.imageHeight = out.image.rows;
        if (out.contentFingerprint == 0) {
            out.contentFingerprint = CaptureHistory::computeImageFingerprint(out.image);
        }
        if (out.thumbnail.empty()) {
            out.thumbnail = HistoryEntry::createThumbnail(out.image);
        }
    }
    return out;
}

std::filesystem::path resolveHistoryCacheDir() {
    return tools3000::core::WinUtils::getAppDataDirectory() / L"cache" / L"capture_history";
}

bool isSafeCacheFileName(const std::string& name) noexcept {
    constexpr std::string_view kPrefix = "entry_";
    constexpr std::string_view kSuffix = ".png";
    if (name.size() <= kPrefix.size() + kSuffix.size()) return false;
    if (name.compare(0, kPrefix.size(), kPrefix) != 0) return false;
    if (name.compare(name.size() - kSuffix.size(), kSuffix.size(), kSuffix) != 0) return false;
    for (size_t i = kPrefix.size(); i < name.size() - kSuffix.size(); ++i) {
        const char ch = name[i];
        if (ch < '0' || ch > '9') return false;
    }
    return true;
}

bool writeBytesAtomically(const std::filesystem::path& targetPath, const void* data, size_t size) {
    static std::atomic<uint64_t> s_tmpSeq{1};
    std::error_code ec;
    const auto parentDir = targetPath.parent_path();
    if (!parentDir.empty()) {
        std::filesystem::create_directories(parentDir, ec);
        if (ec) return false;
    }

    const uint64_t seq = s_tmpSeq.fetch_add(1, std::memory_order_relaxed);
    std::filesystem::path tmpPath = targetPath;
    tmpPath += L".tmp." + std::to_wstring(GetCurrentProcessId()) + L"." + std::to_wstring(seq);

    {
        std::ofstream ofs(tmpPath, std::ios::binary | std::ios::trunc);
        if (!ofs) return false;
        if (data && size > 0) {
            ofs.write(reinterpret_cast<const char*>(data), static_cast<std::streamsize>(size));
        }
        ofs.flush();
        if (!ofs.good()) {
            ofs.close();
            std::filesystem::remove(tmpPath, ec);
            return false;
        }
    }

    if (!MoveFileExW(tmpPath.c_str(), targetPath.c_str(),
                     MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)) {
        std::filesystem::remove(tmpPath, ec);
        return false;
    }
    return true;
}

struct PersistEntrySnapshot {
    uint64_t id = 0;
    CaptureRegion region{};
    int imageWidth = 0;
    int imageHeight = 0;
    uint64_t contentFingerprint = 0;
    std::string timestamp;
    std::string filePath;
    std::string cacheFileName;
    std::string sourceApp;
    std::string windowTitle;
    bool starred = false;
    std::vector<uint8_t> pngBytes;
};

struct PersistBatchSnapshot {
    uint64_t epoch = 0;
    std::filesystem::path cacheDir;
    int maxEntries = 20;
    uint64_t maxDiskBytes = 120ull * 1024ull * 1024ull;
    std::vector<PersistEntrySnapshot> entries;
};

struct ScopedBgIoPriority {
    bool entered = false;
    ScopedBgIoPriority() noexcept {
        entered = tools3000::core::WinUtils::enterBackgroundIoPriority();
    }
    ~ScopedBgIoPriority() noexcept {
        if (entered) {
            tools3000::core::WinUtils::leaveBackgroundIoPriority();
        }
    }
};

void flushPersistSnapshotToDisk(const PersistBatchSnapshot& batch, const std::atomic<uint64_t>& liveEpoch) {
    if (batch.cacheDir.empty()) return;
    if (batch.epoch != liveEpoch.load(std::memory_order_acquire)) return;

    std::error_code ec;
    std::filesystem::create_directories(batch.cacheDir, ec);
    if (ec) {
        LOG_WARN("CaptureHistory: failed to create persistence directory (err={})", ec.value());
        return;
    }

    nlohmann::json entriesJson = nlohmann::json::array();
    std::unordered_set<std::wstring> keptCacheFiles;
    uint64_t usedDiskBytes = 0;
    int nonStarredPersistedCount = 0;

    for (const auto& item : batch.entries) {
        if (batch.epoch != liveEpoch.load(std::memory_order_acquire)) return;
        if (!item.starred && nonStarredPersistedCount >= batch.maxEntries) continue;

        std::string savedCacheFile;
        if (!item.cacheFileName.empty() && isSafeCacheFileName(item.cacheFileName)) {
            const std::wstring wName = tools3000::core::WinUtils::utf8ToWstring(item.cacheFileName);
            const auto pngPath = batch.cacheDir / wName;
            uint64_t pngSize = 0;

            if (std::filesystem::is_regular_file(pngPath, ec) && !ec) {
                pngSize = std::filesystem::file_size(pngPath, ec);
                if (ec) pngSize = 0;
            }
            if (pngSize == 0 && !item.pngBytes.empty()) {
                pngSize = static_cast<uint64_t>(item.pngBytes.size());
            }
            if (pngSize == 0) {
                continue;
            }
            if (!item.starred && usedDiskBytes + pngSize > batch.maxDiskBytes) {
                if (usedDiskBytes > 0 || pngSize > batch.maxDiskBytes) {
                    continue;
                }
            }
            if (!std::filesystem::is_regular_file(pngPath, ec) || ec ||
                std::filesystem::file_size(pngPath, ec) == 0) {
                if (item.pngBytes.empty() ||
                    !writeBytesAtomically(pngPath, item.pngBytes.data(), item.pngBytes.size())) {
                    continue;
                }
            }
            usedDiskBytes += pngSize;
            savedCacheFile = item.cacheFileName;
            keptCacheFiles.insert(tools3000::core::WinUtils::toLower(wName));
        } else {
            if (!hasReadableBackingFile(item.filePath)) {
                continue;
            }
        }

        entriesJson.push_back({
            {"id", item.id},
            {"timestamp", item.timestamp},
            {"filePath", item.filePath},
            {"cacheFile", savedCacheFile},
            {"sourceApp", item.sourceApp},
            {"windowTitle", item.windowTitle},
            {"starred", item.starred},
            {"imageWidth", item.imageWidth},
            {"imageHeight", item.imageHeight},
            {"contentFingerprint", item.contentFingerprint},
            {"region", {
                {"x", item.region.x},
                {"y", item.region.y},
                {"width", item.region.width},
                {"height", item.region.height},
                {"cornerRadius", item.region.cornerRadius}
            }}
        });
        if (!item.starred) {
            ++nonStarredPersistedCount;
        }
    }

    if (batch.epoch != liveEpoch.load(std::memory_order_acquire)) return;

    nlohmann::json root = {
        {"version", 1},
        {"entries", std::move(entriesJson)}
    };
    const std::string serialized = root.dump();
    const auto indexPath = batch.cacheDir / L"index.json";
    if (!writeBytesAtomically(indexPath, serialized.data(), serialized.size())) {
        LOG_WARN("CaptureHistory: failed to write index.json atomically");
        return;
    }

    // 清理已被 LRU 淘汰或失效的孤立 entry_*.png 与遗留临时文件
    for (const auto& dirEntry : std::filesystem::directory_iterator(batch.cacheDir, ec)) {
        if (ec) break;
        if (!dirEntry.is_regular_file(ec) || ec) continue;
        const std::wstring fname = dirEntry.path().filename().wstring();
        const std::wstring lowerName = tools3000::core::WinUtils::toLower(fname);
        if (lowerName == L"index.json") continue;
        const bool isEntryPng = (lowerName.rfind(L"entry_", 0) == 0 &&
                                 lowerName.size() > 10 &&
                                 lowerName.compare(lowerName.size() - 4, 4, L".png") == 0);
        const bool isStaleTmp = (lowerName.find(L".tmp.") != std::wstring::npos);
        if ((isEntryPng && keptCacheFiles.find(lowerName) == keptCacheFiles.end()) || isStaleTmp) {
            std::filesystem::remove(dirEntry.path(), ec);
        }
    }
}

}  // namespace

struct CaptureHistory::PersistCoordinator {
    struct ThreadPoolSavePayload {
        std::shared_ptr<PersistCoordinator> coord;
        HMODULE pinnedModule = nullptr;
    };

    static VOID CALLBACK threadPoolCallback(PTP_CALLBACK_INSTANCE instance, PVOID context) {
        auto* payload = static_cast<ThreadPoolSavePayload*>(context);
        if (!payload) return;
        HMODULE hMod = payload->pinnedModule;
        auto coord = std::move(payload->coord);
        delete payload;

        if (hMod && instance) {
            FreeLibraryWhenCallbackReturns(instance, hMod);
        }
        if (!coord) return;

        ScopedBgIoPriority bgPriority;
        while (true) {
            std::optional<PersistBatchSnapshot> nextBatch;
            {
                std::lock_guard<std::mutex> qlock(coord->queueMutex);
                if (!coord->pending.has_value()) {
                    coord->workerActive = false;
                    break;
                }
                nextBatch = std::move(coord->pending);
                coord->pending.reset();
            }
            if (nextBatch.has_value()) {
                try {
                    std::lock_guard<std::mutex> iolock(coord->ioMutex);
                    flushPersistSnapshotToDisk(*nextBatch, coord->epoch);
                } catch (const std::exception& ex) {
                    LOG_WARN("CaptureHistory: async persistence failed: {}", ex.what());
                } catch (...) {
                    LOG_WARN("CaptureHistory: async persistence caught unknown exception");
                }
            }
        }
    }

    std::mutex queueMutex;
    std::mutex ioMutex;
    std::optional<PersistBatchSnapshot> pending;
    bool workerActive = false;
    std::atomic<uint64_t> epoch{1};
};

CaptureHistory::CaptureHistory()
    : m_persist(std::make_shared<PersistCoordinator>()) {}

CaptureHistory::~CaptureHistory() = default;

// ─────────────────────────────────────────────────────────────────────────────
// HistoryEntry
// ─────────────────────────────────────────────────────────────────────────────

cv::Mat HistoryEntry::createThumbnail(const cv::Mat& source, int maxWidth) {
    if (source.empty()) return {};

    double scale = static_cast<double>(maxWidth) / source.cols;
    if (scale >= 1.0) return source.clone();  // 原图已够小

    cv::Mat thumb;
    cv::resize(source, thumb, cv::Size(), scale, scale, cv::INTER_AREA);
    return thumb;
}

// ─────────────────────────────────────────────────────────────────────────────
// CaptureHistory
// ─────────────────────────────────────────────────────────────────────────────

CaptureHistory& CaptureHistory::instance() {
    static CaptureHistory hist;
    return hist;
}

uint64_t CaptureHistory::computeImageFingerprint(const cv::Mat& image) noexcept {
    if (image.empty() || image.cols <= 0 || image.rows <= 0) {
        return 0;
    }
    constexpr uint64_t kFnvOffset = 14695981039346656037ULL;
    constexpr uint64_t kFnvPrime = 1099511628211ULL;
    uint64_t h = kFnvOffset;
    auto mix64 = [&](uint64_t v) noexcept {
        for (int i = 0; i < 8; ++i) {
            h ^= (v & 0xFFu);
            h *= kFnvPrime;
            v >>= 8;
        }
    };

    mix64(0x494D4731ULL); // "IMG1"
    mix64(static_cast<uint64_t>(image.cols));
    mix64(static_cast<uint64_t>(image.rows));

    // 全像素 64-bit FNV-1a 精确指纹（仅哈希 RGB 3 通道，消除 BGR 24-bit 与 BGRA 32-bit 封装差异）
    const int ch = image.channels();
    const int cols = image.cols;
    const int rows = image.rows;
    if (ch >= 3) {
        for (int y = 0; y < rows; ++y) {
            const uint8_t* rowPtr = image.ptr<uint8_t>(y);
            for (int x = 0; x < cols; ++x) {
                const uint8_t* px = rowPtr + static_cast<size_t>(x) * static_cast<size_t>(ch);
                h ^= static_cast<uint64_t>(px[0]);
                h *= kFnvPrime;
                h ^= static_cast<uint64_t>(px[1]);
                h *= kFnvPrime;
                h ^= static_cast<uint64_t>(px[2]);
                h *= kFnvPrime;
            }
        }
    } else {
        for (int y = 0; y < rows; ++y) {
            const uint8_t* rowPtr = image.ptr<uint8_t>(y);
            const int rowBytes = cols * ch;
            for (int i = 0; i < rowBytes; ++i) {
                h ^= static_cast<uint64_t>(rowPtr[i]);
                h *= kFnvPrime;
            }
        }
    }
    return h;
}

void CaptureHistory::push(const cv::Mat& image, const CaptureRegion& region,
                           const std::string& filePath,
                           const std::vector<uint8_t>* preEncodedPng,
                           const std::string& sourceApp,
                           const std::string& windowTitle) {
    if (image.empty()) {
        LOG_WARN("CaptureHistory: 忽略空图像");
        return;
    }

    HistoryEntry entry;
    entry.thumbnail = HistoryEntry::createThumbnail(image);
    entry.region = region;
    entry.imageWidth = image.cols;
    entry.imageHeight = image.rows;
    entry.contentFingerprint = computeImageFingerprint(image);
    entry.filePath = filePath;
    entry.sourceApp = sourceApp;
    entry.windowTitle = windowTitle;
    entry.starred = false;
    if (entry.region.width <= 0) entry.region.width = image.cols;
    if (entry.region.height <= 0) entry.region.height = image.rows;

    // 磁盘联动按需水合（Disk-Backed Lazy Hydration）：
    // 若本次截图已落盘保存且文件可读，内存仅常驻 ~15KB 的 160px 缩略图与路径，按需从磁盘无损解码；
    // 仅对未落盘的纯剪贴板截图常驻轻量 PNG 压缩字节流，彻底消除 20 张高分屏截图双份驻留堆内存。
    if (!hasReadableBackingFile(entry.filePath)) {
        if (preEncodedPng && !preEncodedPng->empty()) {
            entry.compressedPng = *preEncodedPng;
            entry.compressedPng.shrink_to_fit();
        } else {
            bool encodedOk = false;
            try {
                encodedOk = cv::imencode(".png", image, entry.compressedPng,
                                         {cv::IMWRITE_PNG_COMPRESSION, 1});
            } catch (const cv::Exception&) {
                encodedOk = false;
            }
            if (!encodedOk || entry.compressedPng.empty()) {
                entry.compressedPng.clear();
                entry.image = image.clone();
            } else {
                entry.compressedPng.shrink_to_fit();
            }
        }
    }

    // 生成 ISO 8601 时间戳
    auto now = std::chrono::system_clock::now();
    auto time_t = std::chrono::system_clock::to_time_t(now);
    std::tm localTm{};
    localtime_s(&localTm, &time_t);
    std::ostringstream oss;
    oss << std::put_time(&localTm, "%Y-%m-%dT%H:%M:%S");
    entry.timestamp = oss.str();

    bool shouldPersist = false;
    {
        std::lock_guard lock(m_mutex);
        entry.id = m_nextId++;
        m_totalBytes += computeResidentEntryBytes(entry);
        m_entries.push_front(std::move(entry));

        // 同时限制条目数和按物理内存自适应的纯内存缓存上限；
        // 星标收藏条目严格豁免自动容量与内存淘汰，优先从最旧的非星标条目开始淘汰。
        const size_t adaptiveMaxBytes =
            tools3000::core::currentAdaptiveResourceBudgets().captureHistoryMaxMemoryBytes;
        auto evictOldestNonStarred = [&]() -> bool {
            for (size_t i = m_entries.size(); i > 1; --i) {
                const size_t idx = i - 1;
                if (!m_entries[idx].starred) {
                    const size_t bytes = computeResidentEntryBytes(m_entries[idx]);
                    m_totalBytes = (m_totalBytes > bytes) ? (m_totalBytes - bytes) : 0;
                    m_entries.erase(m_entries.begin() + static_cast<ptrdiff_t>(idx));
                    return true;
                }
            }
            return false;
        };
        while (m_entries.size() > 1 &&
               (static_cast<int>(m_entries.size()) > m_maxSize || m_totalBytes > adaptiveMaxBytes)) {
            if (!evictOldestNonStarred()) {
                // 其余全部为星标收藏：绝不误删星标条目，仅对有磁盘文件背书的最旧条目释放冗余内存 PNG
                bool trimmedMemory = false;
                if (m_totalBytes > adaptiveMaxBytes) {
                    for (size_t i = m_entries.size(); i > 1; --i) {
                        auto& candidate = m_entries[i - 1];
                        const bool hasDiskBacking =
                            hasReadableBackingFile(candidate.filePath) ||
                            hasReadableBackingFile(candidate.cacheFilePath);
                        if (hasDiskBacking && (!candidate.compressedPng.empty() || !candidate.image.empty())) {
                            const size_t beforeBytes = computeResidentEntryBytes(candidate);
                            candidate.compressedPng.clear();
                            candidate.compressedPng.shrink_to_fit();
                            candidate.image.release();
                            const size_t afterBytes = computeResidentEntryBytes(candidate);
                            const size_t freed = (beforeBytes > afterBytes) ? (beforeBytes - afterBytes) : 0;
                            m_totalBytes = (m_totalBytes > freed) ? (m_totalBytes - freed) : 0;
                            trimmedMemory = true;
                            break;
                        }
                    }
                }
                if (!trimmedMemory) {
                    break;
                }
            }
        }
        shouldPersist = m_persistEnabled;
    }

    if (shouldPersist) {
        saveToDiskAsync();
    }

    LOG_INFO("CaptureHistory: 推入新截图, 尺寸={}x{}, 当前历史数={}",
             image.cols, image.rows, count());
}

std::optional<HistoryEntry> CaptureHistory::get(int index) const {
    HistoryEntry snapshot;
    {
        std::lock_guard lock(m_mutex);
        if (index < 0 || index >= static_cast<int>(m_entries.size())) {
            return std::nullopt;
        }
        snapshot = m_entries[index];
    }
    return materializeEntryCopy(snapshot);
}

std::optional<HistoryEntry> CaptureHistory::getById(uint64_t id) const {
    if (id == 0) return std::nullopt;
    HistoryEntry snapshot;
    bool found = false;
    {
        std::lock_guard lock(m_mutex);
        for (const auto& entry : m_entries) {
            if (entry.id == id) {
                snapshot = entry;
                found = true;
                break;
            }
        }
    }
    if (!found) return std::nullopt;
    return materializeEntryCopy(snapshot);
}

std::optional<HistoryEntryMetadata> CaptureHistory::getMetadata(int index) const {
    std::lock_guard lock(m_mutex);
    if (index < 0 || index >= static_cast<int>(m_entries.size())) {
        return std::nullopt;
    }
    const auto& entry = m_entries[index];
    HistoryEntryMetadata meta;
    meta.id = entry.id;
    meta.region = entry.region;
    meta.imageWidth = entry.imageWidth > 0 ? entry.imageWidth : entry.region.width;
    meta.imageHeight = entry.imageHeight > 0 ? entry.imageHeight : entry.region.height;
    meta.contentFingerprint = entry.contentFingerprint;
    meta.timestamp = entry.timestamp;
    meta.filePath = entry.filePath;
    meta.sourceApp = entry.sourceApp;
    meta.windowTitle = entry.windowTitle;
    meta.starred = entry.starred;
    return meta;
}

std::optional<cv::Mat> CaptureHistory::getThumbnail(int index) const {
    uint64_t targetId = 0;
    std::string backingPath;
    {
        std::lock_guard lock(m_mutex);
        if (index < 0 || index >= static_cast<int>(m_entries.size())) {
            return std::nullopt;
        }
        const auto& e = m_entries[index];
        if (!e.thumbnail.empty()) {
            return e.thumbnail.clone();
        }
        targetId = e.id;
        if (!e.filePath.empty() && hasReadableBackingFile(e.filePath)) {
            backingPath = e.filePath;
        } else if (!e.cacheFilePath.empty()) {
            backingPath = e.cacheFilePath;
        }
    }
    if (backingPath.empty()) {
        return std::nullopt;
    }
    const cv::Mat decoded = decodeImageFromDiskPathUtf8(backingPath);
    if (decoded.empty()) {
        return std::nullopt;
    }
    cv::Mat thumb = HistoryEntry::createThumbnail(decoded);
    if (thumb.empty()) {
        return std::nullopt;
    }
    {
        std::lock_guard lock(m_mutex);
        for (auto& e : m_entries) {
            if (e.id == targetId && e.thumbnail.empty()) {
                e.thumbnail = thumb;
                m_totalBytes += thumb.total() * thumb.elemSize();
                break;
            }
        }
    }
    return thumb.clone();
}

std::optional<cv::Mat> CaptureHistory::getThumbnailById(uint64_t id) const {
    if (id == 0) return std::nullopt;
    std::string backingPath;
    {
        std::lock_guard lock(m_mutex);
        for (const auto& entry : m_entries) {
            if (entry.id == id) {
                if (!entry.thumbnail.empty()) {
                    return entry.thumbnail.clone();
                }
                if (!entry.filePath.empty() && hasReadableBackingFile(entry.filePath)) {
                    backingPath = entry.filePath;
                } else if (!entry.cacheFilePath.empty()) {
                    backingPath = entry.cacheFilePath;
                }
                break;
            }
        }
    }
    if (backingPath.empty()) {
        return std::nullopt;
    }
    const cv::Mat decoded = decodeImageFromDiskPathUtf8(backingPath);
    if (decoded.empty()) {
        return std::nullopt;
    }
    cv::Mat thumb = HistoryEntry::createThumbnail(decoded);
    if (thumb.empty()) {
        return std::nullopt;
    }
    {
        std::lock_guard lock(m_mutex);
        for (auto& entry : m_entries) {
            if (entry.id == id && entry.thumbnail.empty()) {
                entry.thumbnail = thumb;
                m_totalBytes += thumb.total() * thumb.elemSize();
                break;
            }
        }
    }
    return thumb.clone();
}

size_t CaptureHistory::totalMemoryBytes() const noexcept {
    std::lock_guard lock(m_mutex);
    return m_totalBytes;
}

int CaptureHistory::count() const {
    std::lock_guard lock(m_mutex);
    return static_cast<int>(m_entries.size());
}

bool CaptureHistory::remove(int index) {
    size_t remaining = 0;
    bool shouldPersist = false;
    {
        std::lock_guard lock(m_mutex);
        if (index < 0 || index >= static_cast<int>(m_entries.size())) {
            return false;
        }
        const auto& target = m_entries[index];
        const size_t entryBytes = computeResidentEntryBytes(target);
        m_totalBytes = (m_totalBytes > entryBytes) ? (m_totalBytes - entryBytes) : 0;
        m_entries.erase(m_entries.begin() + index);
        remaining = m_entries.size();
        shouldPersist = m_persistEnabled;
    }
    if (shouldPersist) {
        saveToDiskAsync();
    }
    LOG_INFO("CaptureHistory: 已移除历史记录 index={}, 剩余={}", index, remaining);
    return true;
}

bool CaptureHistory::removeById(uint64_t id) {
    if (id == 0) return false;
    size_t remaining = 0;
    bool shouldPersist = false;
    {
        std::lock_guard lock(m_mutex);
        auto it = std::find_if(m_entries.begin(), m_entries.end(),
                               [id](const HistoryEntry& e) { return e.id == id; });
        if (it == m_entries.end()) {
            return false;
        }
        const size_t entryBytes = computeResidentEntryBytes(*it);
        m_totalBytes = (m_totalBytes > entryBytes) ? (m_totalBytes - entryBytes) : 0;
        m_entries.erase(it);
        remaining = m_entries.size();
        shouldPersist = m_persistEnabled;
    }
    if (shouldPersist) {
        saveToDiskAsync();
    }
    LOG_INFO("CaptureHistory: 已按 ID 移除历史记录 id={}, 剩余={}", id, remaining);
    return true;
}

bool CaptureHistory::setStarred(uint64_t id, bool starred) {
    if (id == 0) return false;
    bool updated = false;
    bool shouldPersist = false;
    {
        std::lock_guard lock(m_mutex);
        for (auto& entry : m_entries) {
            if (entry.id == id) {
                if (entry.starred != starred) {
                    entry.starred = starred;
                    shouldPersist = m_persistEnabled;
                }
                updated = true;
                break;
            }
        }
    }
    if (shouldPersist) {
        saveToDiskAsync();
    }
    if (updated) {
        LOG_INFO("CaptureHistory: updated starred state id={} starred={}", id, starred ? 1 : 0);
    }
    return updated;
}

bool CaptureHistory::isStarred(uint64_t id) const {
    if (id == 0) return false;
    std::lock_guard lock(m_mutex);
    for (const auto& entry : m_entries) {
        if (entry.id == id) {
            return entry.starred;
        }
    }
    return false;
}

void CaptureHistory::clear(bool includeStarred) {
    bool shouldPersist = false;
    {
        std::lock_guard lock(m_mutex);
        if (includeStarred) {
            m_entries.clear();
            m_totalBytes = 0;
            if (!m_persistEnabled) {
                m_loadedCacheDir.clear();
            } else {
                m_loadedCacheDir = resolveHistoryCacheDir().wstring();
            }
        } else {
            m_entries.erase(
                std::remove_if(m_entries.begin(), m_entries.end(),
                               [](const HistoryEntry& e) { return !e.starred; }),
                m_entries.end());
            size_t total = 0;
            for (const auto& e : m_entries) {
                total += computeResidentEntryBytes(e);
            }
            m_totalBytes = total;
        }
        shouldPersist = m_persistEnabled;
    }
    if (shouldPersist) {
        saveToDiskAsync();
    }
    LOG_INFO("CaptureHistory: 已清空所有历史记录");
}

void CaptureHistory::setMaxSize(int maxSize) {
    bool shouldPersist = false;
    bool trimmed = false;
    int appliedMax = 1;
    {
        std::lock_guard lock(m_mutex);
        m_maxSize = (std::max)(1, maxSize);
        appliedMax = m_maxSize;
        while (static_cast<int>(m_entries.size()) > m_maxSize) {
            bool evictedOne = false;
            for (size_t i = m_entries.size(); i > 0; --i) {
                const size_t idx = i - 1;
                if (!m_entries[idx].starred) {
                    const size_t entryBytes = computeResidentEntryBytes(m_entries[idx]);
                    m_totalBytes = (m_totalBytes > entryBytes) ? (m_totalBytes - entryBytes) : 0;
                    m_entries.erase(m_entries.begin() + static_cast<ptrdiff_t>(idx));
                    trimmed = true;
                    evictedOne = true;
                    break;
                }
            }
            if (!evictedOne) {
                // 全部剩余条目均为星标收藏，严禁误删
                break;
            }
        }
        shouldPersist = (trimmed && m_persistEnabled);
    }
    if (shouldPersist) {
        saveToDiskAsync();
    }
    LOG_INFO("CaptureHistory: 设置最大历史数={}", appliedMax);
}

int CaptureHistory::maxSize() const {
    std::lock_guard lock(m_mutex);
    return m_maxSize;
}

std::string CaptureHistory::toMetadataJson() const {
    std::lock_guard lock(m_mutex);
    nlohmann::json arr = nlohmann::json::array();

    for (int i = 0; i < static_cast<int>(m_entries.size()); ++i) {
        const auto& e = m_entries[i];
        arr.push_back({
            {"id", e.id},
            {"index", i},
            {"timestamp", e.timestamp},
            {"width", e.region.width},
            {"height", e.region.height},
            {"filePath", e.filePath},
            {"sourceApp", e.sourceApp},
            {"windowTitle", e.windowTitle},
            {"starred", e.starred}
        });
    }

    return arr.dump();
}

void CaptureHistory::setPersistEnabled(bool enabled) {
    bool triggerSave = false;
    bool triggerClearCache = false;
    {
        std::lock_guard lock(m_mutex);
        if (m_persistEnabled == enabled) {
            return;
        }
        m_persistEnabled = enabled;
        triggerSave = (enabled && !m_entries.empty());
        triggerClearCache = !enabled;
    }
    LOG_INFO("CaptureHistory: persistence {}", enabled ? "enabled" : "disabled");
    if (triggerSave) {
        saveToDiskAsync();
    } else if (triggerClearCache) {
        // 方案 B2：关闭「重启后保留截图历史」立即清扫内部磁盘缓存目录，做到零残留；
        // 同步剔除仅依赖被删缓存文件背书（已无内存数据与正式用户落盘文件）的历史项，防止 UI 出现破损空白卡。
        clearPersistedCache();
        {
            std::lock_guard lock(m_mutex);
            m_entries.erase(
                std::remove_if(m_entries.begin(), m_entries.end(), [](const HistoryEntry& e) {
                    return e.image.empty() &&
                           e.compressedPng.empty() &&
                           !hasReadableBackingFile(e.filePath);
                }),
                m_entries.end());
            size_t total = 0;
            for (const auto& e : m_entries) {
                total += computeResidentEntryBytes(e);
            }
            m_totalBytes = total;
        }
    }
}

bool CaptureHistory::isPersistEnabled() const {
    std::lock_guard lock(m_mutex);
    return m_persistEnabled;
}

void CaptureHistory::loadFromDiskIfNeeded() {
    const auto cacheDir = resolveHistoryCacheDir();
    const std::wstring cacheDirKey = tools3000::core::WinUtils::toLower(cacheDir.wstring());
    int maxAllowed = 20;
    {
        std::lock_guard lock(m_mutex);
        if (!m_persistEnabled) {
            return;
        }
        if (m_loadedCacheDir == cacheDirKey) {
            return;
        }
        m_loadedCacheDir = cacheDirKey;
        maxAllowed = m_maxSize;
    }

    const auto indexPath = cacheDir / L"index.json";
    std::error_code ec;
    if (!std::filesystem::is_regular_file(indexPath, ec) || ec) {
        return;
    }

    std::string rawJson;
    {
        std::ifstream ifs(indexPath, std::ios::binary);
        if (!ifs) return;
        std::ostringstream oss;
        oss << ifs.rdbuf();
        rawJson = oss.str();
    }
    if (rawJson.empty()) return;

    nlohmann::json root;
    try {
        root = nlohmann::json::parse(rawJson);
    } catch (const std::exception& ex) {
        LOG_WARN("CaptureHistory: corrupt index.json ignored: {}", ex.what());
        return;
    }

    if (!root.is_object() || !root.contains("entries") || !root["entries"].is_array()) {
        return;
    }

    std::vector<HistoryEntry> restored;
    restored.reserve(static_cast<size_t>(std::max(1, maxAllowed)));
    uint64_t maxLoadedId = 0;
    bool needsSelfHeal = false;

    for (const auto& item : root["entries"]) {
        if (!item.is_object()) {
            needsSelfHeal = true;
            continue;
        }
        const uint64_t id = item.value("id", static_cast<uint64_t>(0));
        if (id == 0) {
            needsSelfHeal = true;
            continue;
        }
        const std::string filePath = item.value("filePath", std::string{});
        const std::string cacheFile = item.value("cacheFile", std::string{});

        std::string resolvedCachePath;
        if (!cacheFile.empty()) {
            if (!isSafeCacheFileName(cacheFile)) {
                needsSelfHeal = true;
                continue;
            }
            const auto candidate = cacheDir / tools3000::core::WinUtils::utf8ToWstring(cacheFile);
            const std::string candidateUtf8 = tools3000::core::WinUtils::pathToUtf8(candidate);
            if (!hasReadableBackingFile(candidateUtf8)) {
                needsSelfHeal = true;
                continue;
            }
            resolvedCachePath = candidateUtf8;
        } else {
            if (!hasReadableBackingFile(filePath)) {
                needsSelfHeal = true;
                continue;
            }
        }

        HistoryEntry entry;
        entry.id = id;
        entry.timestamp = item.value("timestamp", std::string{});
        entry.filePath = filePath;
        entry.cacheFilePath = std::move(resolvedCachePath);
        entry.sourceApp = item.value("sourceApp", std::string{});
        entry.windowTitle = item.value("windowTitle", std::string{});
        entry.starred = item.value("starred", false);
        entry.imageWidth = item.value("imageWidth", 0);
        entry.imageHeight = item.value("imageHeight", 0);
        entry.contentFingerprint = item.value("contentFingerprint", static_cast<uint64_t>(0));
        if (item.contains("region") && item["region"].is_object()) {
            const auto& reg = item["region"];
            entry.region.x = reg.value("x", 0);
            entry.region.y = reg.value("y", 0);
            entry.region.width = reg.value("width", entry.imageWidth);
            entry.region.height = reg.value("height", entry.imageHeight);
            entry.region.cornerRadius = reg.value("cornerRadius", 0.0f);
        } else {
            entry.region.width = entry.imageWidth;
            entry.region.height = entry.imageHeight;
        }

        maxLoadedId = (std::max)(maxLoadedId, entry.id);
        restored.push_back(std::move(entry));
    }

    size_t restoredCount = 0;
    {
        std::lock_guard lock(m_mutex);
        if (maxLoadedId >= m_nextId) {
            m_nextId = maxLoadedId + 1;
        }
        std::unordered_set<uint64_t> existingIds;
        int nonStarredCount = 0;
        for (const auto& e : m_entries) {
            existingIds.insert(e.id);
            if (!e.starred) {
                ++nonStarredCount;
            }
        }
        for (auto& e : restored) {
            if (!e.starred && nonStarredCount >= m_maxSize) continue;
            if (existingIds.insert(e.id).second) {
                const bool isStar = e.starred;
                m_entries.push_back(std::move(e));
                if (!isStar) {
                    ++nonStarredCount;
                }
                ++restoredCount;
            }
        }
    }

    if (restoredCount > 0 || needsSelfHeal) {
        LOG_INFO("CaptureHistory: restored {} persisted entries (selfHeal={})",
                 restoredCount, needsSelfHeal ? 1 : 0);
    }
    if (needsSelfHeal && isPersistEnabled()) {
        saveToDiskAsync();
    }
}

void CaptureHistory::saveToDiskAsync() {
    PersistBatchSnapshot snapshot;
    std::shared_ptr<PersistCoordinator> coord;
    {
        std::lock_guard lock(m_mutex);
        if (!m_persistEnabled || !m_persist) {
            return;
        }
        coord = m_persist;
        snapshot.epoch = coord->epoch.load(std::memory_order_acquire);
        snapshot.cacheDir = resolveHistoryCacheDir();
        snapshot.maxEntries = m_maxSize;
        snapshot.maxDiskBytes = MAX_DISK_CACHE_BYTES;
        snapshot.entries.reserve(m_entries.size());

        for (const auto& e : m_entries) {
            PersistEntrySnapshot pe;
            pe.id = e.id;
            pe.region = e.region;
            pe.imageWidth = e.imageWidth;
            pe.imageHeight = e.imageHeight;
            pe.contentFingerprint = e.contentFingerprint;
            pe.timestamp = e.timestamp;
            pe.filePath = e.filePath;
            pe.sourceApp = e.sourceApp;
            pe.windowTitle = e.windowTitle;
            pe.starred = e.starred;

            const bool userFileReadable = !e.filePath.empty() &&
                                          e.compressedPng.empty() &&
                                          e.cacheFilePath.empty() &&
                                          hasReadableBackingFile(e.filePath);
            if (!userFileReadable) {
                if (!e.compressedPng.empty()) {
                    pe.cacheFileName = "entry_" + std::to_string(e.id) + ".png";
                    pe.pngBytes = e.compressedPng;
                } else if (!e.cacheFilePath.empty()) {
                    pe.cacheFileName = "entry_" + std::to_string(e.id) + ".png";
                } else if (!e.image.empty()) {
                    std::vector<uint8_t> encoded;
                    try {
                        if (cv::imencode(".png", e.image, encoded, {cv::IMWRITE_PNG_COMPRESSION, 1}) &&
                            !encoded.empty()) {
                            pe.cacheFileName = "entry_" + std::to_string(e.id) + ".png";
                            pe.pngBytes = std::move(encoded);
                        }
                    } catch (const cv::Exception&) {
                    }
                }
            }
            snapshot.entries.push_back(std::move(pe));
        }
    }

    bool shouldLaunchWorker = false;
    {
        std::lock_guard<std::mutex> qlock(coord->queueMutex);
        coord->pending = std::move(snapshot);
        if (!coord->workerActive) {
            coord->workerActive = true;
            shouldLaunchWorker = true;
        }
    }

    if (!shouldLaunchWorker) {
        return;
    }

    // 锁定模块引用直至线程池回调返回，杜绝 DLL 卸载 UAF 与 Loader Lock 死锁
    HMODULE hMod = nullptr;
    GetModuleHandleExW(
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        reinterpret_cast<LPCWSTR>(&PersistCoordinator::threadPoolCallback),
        &hMod);

    auto* payload = new (std::nothrow) PersistCoordinator::ThreadPoolSavePayload{coord, hMod};
    if (!payload || !TrySubmitThreadpoolCallback(&PersistCoordinator::threadPoolCallback, payload, nullptr)) {
        delete payload;
        if (hMod) {
            FreeLibrary(hMod);
        }
        // 极端降级：线程池不可用时同步写完并释放 workerActive 状态
        std::optional<PersistBatchSnapshot> fallbackBatch;
        {
            std::lock_guard<std::mutex> qlock(coord->queueMutex);
            fallbackBatch = std::move(coord->pending);
            coord->pending.reset();
            coord->workerActive = false;
        }
        if (fallbackBatch.has_value()) {
            try {
                std::lock_guard<std::mutex> iolock(coord->ioMutex);
                flushPersistSnapshotToDisk(*fallbackBatch, coord->epoch);
            } catch (...) {
            }
        }
    }
}

void CaptureHistory::clearPersistedCache() {
    std::shared_ptr<PersistCoordinator> coord;
    {
        std::lock_guard lock(m_mutex);
        coord = m_persist;
        m_loadedCacheDir.clear();
        for (auto& e : m_entries) {
            e.cacheFilePath.clear();
        }
    }
    if (coord) {
        coord->epoch.fetch_add(1, std::memory_order_acq_rel);
        {
            std::lock_guard<std::mutex> qlock(coord->queueMutex);
            coord->pending.reset();
        }
        std::lock_guard<std::mutex> iolock(coord->ioMutex);
        const auto cacheDir = resolveHistoryCacheDir();
        std::error_code ec;
        if (std::filesystem::is_directory(cacheDir, ec) && !ec) {
            for (const auto& dirEntry : std::filesystem::directory_iterator(cacheDir, ec)) {
                if (ec) break;
                if (!dirEntry.is_regular_file(ec) || ec) continue;
                std::filesystem::remove(dirEntry.path(), ec);
            }
        }
    }
    LOG_INFO("CaptureHistory: cleared persisted disk cache");
}

}  // namespace tools3000::capture
