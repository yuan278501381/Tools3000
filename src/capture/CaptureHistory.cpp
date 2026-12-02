// ─────────────────────────────────────────────────────────────────────────────
// CaptureHistory.cpp — 截图历史记录管理器实现
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureHistory.h"
#include "core/logger/Logger.h"
#include "core/utils/TraceId.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/WinUtils.h"

#include <opencv2/imgcodecs.hpp>
#include <opencv2/imgproc.hpp>
#include <algorithm>
#include <chrono>
#include <filesystem>
#include <fstream>
#include <iomanip>
#include <sstream>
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
    if (!stored.image.empty()) {
        out.image = stored.image.clone();
    } else if (!stored.compressedPng.empty()) {
        out.image = cv::imdecode(stored.compressedPng, cv::IMREAD_UNCHANGED);
    } else if (!stored.filePath.empty()) {
        out.image = decodeImageFromDiskPathUtf8(stored.filePath);
    }
    if (!out.image.empty()) {
        if (out.imageWidth <= 0) out.imageWidth = out.image.cols;
        if (out.imageHeight <= 0) out.imageHeight = out.image.rows;
        if (out.contentFingerprint == 0) {
            out.contentFingerprint = CaptureHistory::computeImageFingerprint(out.image);
        }
    }
    return out;
}

}  // namespace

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
                           const std::vector<uint8_t>* preEncodedPng) {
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

    {
        std::lock_guard lock(m_mutex);
        entry.id = m_nextId++;
        m_totalBytes += computeResidentEntryBytes(entry);
        m_entries.push_front(std::move(entry));

        // 同时限制条目数和按物理内存自适应的纯内存缓存上限；有磁盘文件背书时历史常驻仅约 ~15KB 缩略图。
        const size_t adaptiveMaxBytes =
            tools3000::core::currentAdaptiveResourceBudgets().captureHistoryMaxMemoryBytes;
        while (m_entries.size() > 1 &&
               (static_cast<int>(m_entries.size()) > m_maxSize || m_totalBytes > adaptiveMaxBytes)) {
            const auto& oldest = m_entries.back();
            const size_t oldestBytes = computeResidentEntryBytes(oldest);
            m_totalBytes = (m_totalBytes > oldestBytes) ? (m_totalBytes - oldestBytes) : 0;
            m_entries.pop_back();
        }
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
    return meta;
}

std::optional<cv::Mat> CaptureHistory::getThumbnail(int index) const {
    std::lock_guard lock(m_mutex);
    if (index < 0 || index >= static_cast<int>(m_entries.size())) {
        return std::nullopt;
    }
    if (m_entries[index].thumbnail.empty()) {
        return std::nullopt;
    }
    return m_entries[index].thumbnail.clone();
}

std::optional<cv::Mat> CaptureHistory::getThumbnailById(uint64_t id) const {
    if (id == 0) return std::nullopt;
    std::lock_guard lock(m_mutex);
    for (const auto& entry : m_entries) {
        if (entry.id == id) {
            if (entry.thumbnail.empty()) return std::nullopt;
            return entry.thumbnail.clone();
        }
    }
    return std::nullopt;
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
    }
    LOG_INFO("CaptureHistory: 已移除历史记录 index={}, 剩余={}", index, remaining);
    return true;
}

bool CaptureHistory::removeById(uint64_t id) {
    if (id == 0) return false;
    size_t remaining = 0;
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
    }
    LOG_INFO("CaptureHistory: 已按 ID 移除历史记录 id={}, 剩余={}", id, remaining);
    return true;
}

void CaptureHistory::clear() {
    std::lock_guard lock(m_mutex);
    m_entries.clear();
    m_totalBytes = 0;
    LOG_INFO("CaptureHistory: 已清空所有历史记录");
}

void CaptureHistory::setMaxSize(int maxSize) {
    std::lock_guard lock(m_mutex);
    m_maxSize = std::max(1, maxSize);
    while (static_cast<int>(m_entries.size()) > m_maxSize) {
        const auto& oldest = m_entries.back();
        const size_t oldestBytes = computeResidentEntryBytes(oldest);
        m_totalBytes = (m_totalBytes > oldestBytes) ? (m_totalBytes - oldestBytes) : 0;
        m_entries.pop_back();
    }
    LOG_INFO("CaptureHistory: 设置最大历史数={}", m_maxSize);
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
            {"filePath", e.filePath}
        });
    }

    return arr.dump();
}

}  // namespace tools3000::capture
