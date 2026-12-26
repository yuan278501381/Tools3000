// ─────────────────────────────────────────────────────────────────────────────
// ClipboardTrashBridge.cpp — 剪贴板回收站（软删除后悔药）C++ 桥接与策略同步
// ─────────────────────────────────────────────────────────────────────────────

#include "clipboard/ClipboardManager.h"
#include "clipboard/ClipboardRustFfi.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"

#include <algorithm>
#include <fstream>
#include <string>
#include <vector>

namespace tools3000::clipboard {

namespace {

std::string consumeRustTrashJson(char* ptr) {
    if (!ptr) return {};
    std::string out(ptr);
    t3k_clip_free_string(ptr);
    return out;
}

std::vector<uint64_t> parseTrashedIdsArray(const std::string& rawJson, uint32_t& outRemoved) {
    outRemoved = 0;
    std::vector<uint64_t> ids;
    if (rawJson.empty()) return ids;
    try {
        const auto parsed = nlohmann::json::parse(rawJson);
        if (!parsed.is_object()) return ids;
        outRemoved = parsed.value("removed", static_cast<uint32_t>(0));
        if (parsed.contains("trashedIds") && parsed["trashedIds"].is_array()) {
            ids.reserve(parsed["trashedIds"].size());
            for (const auto& v : parsed["trashedIds"]) {
                if (v.is_number_unsigned() || v.is_number_integer()) {
                    const uint64_t id = v.get<uint64_t>();
                    if (id > 0) ids.push_back(id);
                }
            }
        }
    } catch (...) {
    }
    return ids;
}

constexpr size_t kMaxPreloadDeletedImageBytes = 32u * 1024u * 1024u;
constexpr size_t kMaxPreloadTotalDeletedImageBytes = 96u * 1024u * 1024u;

std::vector<std::string> parseStringArrayJson(const std::string& rawJson) {
    std::vector<std::string> out;
    if (rawJson.empty()) return out;
    try {
        const auto parsed = nlohmann::json::parse(rawJson);
        if (!parsed.is_array()) return out;
        out.reserve(parsed.size());
        for (const auto& v : parsed) {
            if (v.is_string()) {
                const auto s = v.get<std::string>();
                if (!s.empty()) out.push_back(s);
            }
        }
    } catch (...) {
    }
    return out;
}

bool readPngBytesBounded(const std::filesystem::path& path,
                         std::vector<uint8_t>& outBytes,
                         size_t remainingBudget) {
    outBytes.clear();
    if (path.empty() || remainingBudget == 0) return false;
    std::ifstream ifs(path, std::ios::binary | std::ios::ate);
    if (!ifs) return false;
    const std::streamoff sz = ifs.tellg();
    if (sz <= 0) return false;
    const size_t uSize = static_cast<size_t>(sz);
    if (uSize > kMaxPreloadDeletedImageBytes || uSize > remainingBudget) return false;
    outBytes.resize(uSize);
    ifs.seekg(0, std::ios::beg);
    return static_cast<bool>(ifs.read(reinterpret_cast<char*>(outBytes.data()), sz));
}

}  // namespace

ClipboardManager::PendingDeletedImagesSnapshot
ClipboardManager::capturePendingDeletedImagesForIds(
    const std::vector<uint64_t>& ids,
    bool skipPinned,
    bool fromTrash) const {
    PendingDeletedImagesSnapshot snap{};
    const std::string raw = consumeRustTrashJson(t3k_clip_collect_image_files_for_delete_json(
        ids.empty() ? nullptr : ids.data(),
        static_cast<uint32_t>(ids.size()),
        skipPinned ? 1 : 0,
        fromTrash ? 1 : 0));
    const auto relNames = parseStringArrayJson(raw);
    if (relNames.empty()) return snap;

    const bool willGcImmediately = fromTrash || (getSettings().trashRetentionDays == 0);
    size_t preloadBudget = kMaxPreloadTotalDeletedImageBytes;
    snap.imagePaths.reserve(relNames.size());
    for (const auto& rel : relNames) {
        const auto absPath = resolveSafeBlobFile(rel);
        if (absPath.empty()) continue;
        snap.imagePaths.push_back(absPath);
        if (willGcImmediately) {
            std::vector<uint8_t> bytes;
            if (readPngBytesBounded(absPath, bytes, preloadBudget) && !bytes.empty()) {
                preloadBudget -= bytes.size();
                snap.preloadedPngBytes.push_back(std::move(bytes));
            }
        }
    }
    return snap;
}

ClipboardManager::PendingDeletedImagesSnapshot
ClipboardManager::capturePendingDeletedImagesForClear(bool keepPinned) const {
    PendingDeletedImagesSnapshot snap{};
    const std::string raw = consumeRustTrashJson(
        t3k_clip_collect_image_files_for_clear_json(keepPinned ? 1 : 0));
    const auto relNames = parseStringArrayJson(raw);
    if (relNames.empty()) return snap;

    const bool willGcImmediately = (getSettings().trashRetentionDays == 0);
    size_t preloadBudget = kMaxPreloadTotalDeletedImageBytes;
    snap.imagePaths.reserve(relNames.size());
    for (const auto& rel : relNames) {
        const auto absPath = resolveSafeBlobFile(rel);
        if (absPath.empty()) continue;
        snap.imagePaths.push_back(absPath);
        if (willGcImmediately) {
            std::vector<uint8_t> bytes;
            if (readPngBytesBounded(absPath, bytes, preloadBudget) && !bytes.empty()) {
                preloadBudget -= bytes.size();
                snap.preloadedPngBytes.push_back(std::move(bytes));
            }
        }
    }
    return snap;
}

void ClipboardManager::publishDeletedImagesEvent(PendingDeletedImagesSnapshot&& snap) const {
    if (snap.empty()) return;
    tools3000::core::ClipboardImagesDeletedEvent ev{};
    ev.imagePaths = std::move(snap.imagePaths);
    ev.preloadedPngBytes = std::move(snap.preloadedPngBytes);
    tools3000::core::EventBus::instance().publish(ev);
}

void ClipboardManager::syncTrashSettingsOnLoad(ClipboardSettings& loaded) const {
    auto& cfg = tools3000::core::ConfigManager::instance();
    loaded.trashRetentionDays = std::clamp(
        cfg.get<int>("/clipboard/trashRetentionDays", kDefaultClipboardTrashRetentionDays),
        0,
        kMaxClipboardTrashRetentionDays);
}

void ClipboardManager::applyTrashPolicyFromSettings(int retentionDays) const {
    const int clamped = std::clamp(retentionDays, 0, kMaxClipboardTrashRetentionDays);
    t3k_clip_set_trash_policy(
        static_cast<uint32_t>(clamped),
        static_cast<uint32_t>(kDefaultClipboardTrashMaxItems));
}

std::string ClipboardManager::queryTrashRawJson(
    const std::string& query,
    uint32_t offset,
    uint32_t limit) const {
    if (!m_initialized.load(std::memory_order_acquire)) {
        return R"({"total":0,"matched":0,"trashCount":0,"retentionDays":7,"maxItems":100,"items":[]})";
    }
    if (!m_storeReady.load(std::memory_order_acquire)) {
        triggerDeferredStoreLoad();
        return R"({"total":0,"matched":0,"trashCount":0,"retentionDays":7,"maxItems":100,"items":[]})";
    }
    if (!m_storeInitOk.load(std::memory_order_acquire)) {
        return R"({"total":0,"matched":0,"trashCount":0,"retentionDays":7,"maxItems":100,"items":[]})";
    }
    const uint32_t effectiveLimit = (limit == 0) ? static_cast<uint32_t>(kDefaultClipboardTrashMaxItems) : limit;
    std::string raw = consumeRustTrashJson(
        t3k_clip_query_trash_json(query.c_str(), effectiveLimit, offset));
    if (raw.empty()) {
        return R"({"total":0,"matched":0,"trashCount":0,"retentionDays":7,"maxItems":100,"items":[]})";
    }
    return raw;
}

nlohmann::json ClipboardManager::queryTrash(
    const std::string& query,
    uint32_t offset,
    uint32_t limit) const {
    const std::string raw = queryTrashRawJson(query, offset, limit);
    try {
        auto parsed = nlohmann::json::parse(raw);
        if (parsed.is_object() && parsed.contains("items") && parsed["items"].is_array()) {
            parsed["appMeta"] = buildAppMetadataForItems(parsed["items"]);
        }
        return parsed;
    } catch (...) {
        return {
            {"total", 0},
            {"matched", 0},
            {"trashCount", 0},
            {"retentionDays", getSettings().trashRetentionDays},
            {"maxItems", kDefaultClipboardTrashMaxItems},
            {"items", nlohmann::json::array()},
            {"appMeta", nlohmann::json::object()}
        };
    }
}

uint32_t ClipboardManager::restoreTrashItems(const std::vector<uint64_t>& ids) {
    if (!m_initialized.load(std::memory_order_acquire) || ids.empty() || !waitForStoreReady()) {
        return 0;
    }
    const uint32_t restored = t3k_clip_restore_trash_items(
        ids.data(), static_cast<uint32_t>(ids.size()));
    if (restored > 0) {
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_clp_trash");
        LOG_INFO("ClipboardManager: restored {} items from trash", restored);
        notifyChanged({{"trashRestored", restored}});
    }
    return restored;
}

uint32_t ClipboardManager::restoreAllTrash() {
    if (!m_initialized.load(std::memory_order_acquire) || !waitForStoreReady()) {
        return 0;
    }
    const uint32_t restored = t3k_clip_restore_all_trash();
    if (restored > 0) {
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_clp_trash");
        LOG_INFO("ClipboardManager: restored all {} items from trash", restored);
        notifyChanged({{"trashRestoredAll", restored}});
    }
    return restored;
}

uint32_t ClipboardManager::purgeTrashItems(const std::vector<uint64_t>& ids) {
    if (!m_initialized.load(std::memory_order_acquire) || ids.empty() || !waitForStoreReady()) {
        return 0;
    }
    auto deletedImgs = capturePendingDeletedImagesForIds(ids, /*skipPinned=*/false, /*fromTrash=*/true);
    const uint32_t purged = t3k_clip_purge_trash_items(
        ids.data(), static_cast<uint32_t>(ids.size()));
    if (purged > 0) {
        publishDeletedImagesEvent(std::move(deletedImgs));
        LOG_INFO("ClipboardManager: permanently purged {} items from trash", purged);
        notifyChanged({{"trashPurged", purged}});
    }
    return purged;
}

uint32_t ClipboardManager::emptyTrash() {
    if (!m_initialized.load(std::memory_order_acquire) || !waitForStoreReady()) {
        return 0;
    }
    auto deletedImgs = capturePendingDeletedImagesForIds({}, /*skipPinned=*/false, /*fromTrash=*/true);
    const uint32_t purged = t3k_clip_empty_trash();
    if (purged > 0) {
        publishDeletedImagesEvent(std::move(deletedImgs));
        LOG_INFO("ClipboardManager: emptied trash ({} items purged)", purged);
        notifyChanged({{"trashEmptied", purged}});
    }
    return purged;
}

std::vector<uint64_t> ClipboardManager::deleteItemReturningTrashedIds(uint64_t id) {
    if (id == 0) return {};
    return deleteItemsReturningTrashedIds({id}, /*skipPinned=*/false);
}

std::vector<uint64_t> ClipboardManager::deleteItemsReturningTrashedIds(
    const std::vector<uint64_t>& ids,
    bool skipPinned) {
    if (!m_initialized.load(std::memory_order_acquire) || ids.empty() || !waitForStoreReady()) {
        return {};
    }
    auto deletedImgs = capturePendingDeletedImagesForIds(ids, skipPinned, /*fromTrash=*/false);
    const std::string raw = consumeRustTrashJson(t3k_clip_delete_items_batch_with_ids_json(
        ids.data(), static_cast<uint32_t>(ids.size()), skipPinned ? 1 : 0));
    uint32_t removed = 0;
    auto trashedIds = parseTrashedIdsArray(raw, removed);
    if (removed > 0) {
        publishDeletedImagesEvent(std::move(deletedImgs));
        notifyChanged({{"batchDeleted", removed}, {"trashedCount", trashedIds.size()}});
    }
    return trashedIds;
}

std::vector<uint64_t> ClipboardManager::clearHistoryReturningTrashedIds(bool keepPinned) {
    if (!m_initialized.load(std::memory_order_acquire) || !waitForStoreReady()) {
        return {};
    }
    auto deletedImgs = capturePendingDeletedImagesForClear(keepPinned);
    const std::string raw = consumeRustTrashJson(
        t3k_clip_clear_history_with_ids_json(keepPinned ? 1 : 0));
    uint32_t removed = 0;
    auto trashedIds = parseTrashedIdsArray(raw, removed);
    if (removed > 0) {
        publishDeletedImagesEvent(std::move(deletedImgs));
    }
    notifyChanged({{"cleared", true}, {"removed", removed}, {"trashedCount", trashedIds.size()}});
    return trashedIds;
}

}  // namespace tools3000::clipboard
