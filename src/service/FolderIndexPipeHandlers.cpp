#include "FolderIndexPipeHandlers.h"

#include "../common/VolumeMountPolicy.h"
#include "../common/search_protocol/FolderIndexStore.h"

#include <windows.h>
#include <spdlog/spdlog.h>

#include <algorithm>
#include <cctype>
#include <mutex>
#include <unordered_map>
#include <unordered_set>

namespace tools3000::service::folder_pipe {

namespace {

namespace vm = tools3000::common::volume_mount;
namespace vp = tools3000::service::volume_policy;

// 外部网络盘 / UNC / 自定义目录分块同步暂存表（遵守单帧 < 1MB 管道约束，Commit 时原子换表）
struct ExternalFolderStagingBuffer {
    std::string volumeKey;
    uint64_t syncToken = 0;
    MftParser::ExternalFolderDescriptor desc{};
    std::vector<FileRecordInit> records;
    uint64_t updatedTickMs = 0;
};

std::mutex g_ExternalFolderStagingMutex;
std::unordered_map<std::string, ExternalFolderStagingBuffer> g_ExternalFolderStaging;

std::string resolveExternalFolderVolumeKeyFromJson(const nlohmann::json& reqJson) {
    if (reqJson.contains("volumeKey") && reqJson["volumeKey"].is_string()) {
        const std::string vk = reqJson["volumeKey"].get<std::string>();
        if (vm::isExternalFolderVolumeKey(vk)) return vk;
    }
    if (reqJson.contains("rootPath") && reqJson["rootPath"].is_string()) {
        const std::wstring wRoot = vm::utf8ToWide(reqJson["rootPath"].get<std::string>());
        return vm::makeExternalFolderVolumeKey(wRoot);
    }
    return {};
}

bool parseCompactExternalRecordJson(const nlohmann::json& row, FileRecordInit& out) {
    out = FileRecordInit{};
    if (row.is_array()) {
        // 紧凑编码: [id, parentId, nameUtf8, isDir(0/1), attrs, fileSize, creationTime, lastWriteTime]
        if (row.size() < 8) return false;
        if (!row[0].is_number_unsigned() && !row[0].is_number_integer()) return false;
        if (!row[1].is_number_unsigned() && !row[1].is_number_integer()) return false;
        if (!row[2].is_string()) return false;
        out.fileReferenceNumber = row[0].get<uint64_t>();
        out.parentFileReferenceNumber = row[1].get<uint64_t>();
        out.fileName = vm::utf8ToWide(row[2].get_ref<const std::string&>());
        out.isDirectory = row[3].is_boolean() ? row[3].get<bool>() : (row[3].get<int>() != 0);
        out.fileAttributes = row[4].get<uint32_t>();
        out.fileSize = out.isDirectory ? 0ULL : row[5].get<uint64_t>();
        out.creationTime = row[6].get<uint64_t>();
        out.lastWriteTime = row[7].get<uint64_t>();
        return out.fileReferenceNumber != 0 && !out.fileName.empty();
    }
    if (row.is_object()) {
        out.fileReferenceNumber = row.value("id", uint64_t{0});
        out.parentFileReferenceNumber = row.value("parentId", uint64_t{0});
        out.fileName = vm::utf8ToWide(row.value("name", std::string{}));
        out.isDirectory = row.value("isDir", false);
        out.fileAttributes = row.value("attrs", uint32_t{0});
        out.fileSize = out.isDirectory ? 0ULL : row.value("size", uint64_t{0});
        out.creationTime = row.value("ctime", uint64_t{0});
        out.lastWriteTime = row.value("mtime", uint64_t{0});
        return out.fileReferenceNumber != 0 && !out.fileName.empty();
    }
    return false;
}

std::shared_ptr<MftParser> findOrCreateExternalFolderParser(
    const FolderIndexPipeContext& ctx,
    const std::string& volumeKey,
    const MftParser::ExternalFolderDescriptor& desc,
    bool createIfMissing) {
    if (volumeKey.empty() || !ctx.parsersMutex || !ctx.parsers) return nullptr;
    {
        std::shared_lock<std::shared_mutex> lock(*ctx.parsersMutex);
        for (const auto& p : *ctx.parsers) {
            if (p && p->isExternalFolderVolume() && p->getVolumeKey() == volumeKey) {
                return p;
            }
        }
    }
    if (!createIfMissing) return nullptr;

    auto parser = std::make_shared<MftParser>();
    if (!parser->InitializeExternalFolder(desc)) {
        return nullptr;
    }
    std::unique_lock<std::shared_mutex> lock(*ctx.parsersMutex);
    for (const auto& p : *ctx.parsers) {
        if (p && p->isExternalFolderVolume() && p->getVolumeKey() == volumeKey) {
            return p;
        }
    }
    ctx.parsers->push_back(parser);
    return parser;
}

MftParser::ExternalFolderDescriptor parseExternalFolderDescriptor(
    const nlohmann::json& reqJson,
    const std::string& volKey,
    bool defaultOnline) {
    MftParser::ExternalFolderDescriptor desc{};
    desc.folderId = reqJson.value("folderId", volKey);
    desc.rootPath = vm::normalizeFolderRoot(vm::utf8ToWide(reqJson.value("rootPath", std::string{})));
    desc.displayLabel = vm::utf8ToWide(reqJson.value("displayLabel", std::string{}));
    desc.remoteUnc = vm::utf8ToWide(reqJson.value("remoteUnc", std::string{}));
    desc.isNetworkDrive = reqJson.value("isNetworkDrive", false);
    desc.online = reqJson.value("online", defaultOnline);
    desc.lastSyncEpochSec = reqJson.value("lastSyncEpochSec", uint64_t{0});
    return desc;
}

}  // namespace

bool isFolderIndexPipeAction(std::string_view action) noexcept {
    return action == "folderIndexBegin" ||
           action == "folderIndexChunk" ||
           action == "folderIndexCommit" ||
           action == "folderIndexDelta" ||
           action == "folderIndexSetState" ||
           action == "folderIndexRemove" ||
           action == "folderIndexStatus";
}

bool tryHandleFolderIndexPipeAction(
    std::string_view act,
    const nlohmann::json& reqJson,
    const FolderIndexPipeContext& ctx,
    nlohmann::json& outResponse) {
    if (act == "folderIndexBegin") {
        const std::string rawRootUtf8 = reqJson.value("rootPath", std::string{});
        const std::wstring normRoot = vm::normalizeFolderRoot(vm::utf8ToWide(rawRootUtf8));
        if (normRoot.empty()) {
            outResponse = {{"success", false}, {"error", "invalid rootPath"}};
            return true;
        }
        const std::string volKey = vm::makeExternalFolderVolumeKey(normRoot);
        const uint64_t syncToken = reqJson.value("syncToken", uint64_t{GetTickCount64()});
        const size_t expected = static_cast<size_t>(
            (std::min<uint64_t>)(reqJson.value("totalExpectedRecords", uint64_t{0}),
                                 tools3000::service::folder_index::kMaxFolderSnapshotRecords));

        MftParser::ExternalFolderDescriptor desc = parseExternalFolderDescriptor(reqJson, volKey, /*defaultOnline=*/true);
        desc.rootPath = normRoot;

        {
            std::lock_guard<std::mutex> lk(g_ExternalFolderStagingMutex);
            // 顺带清理超 5 分钟未提交的孤儿暂存缓冲
            const uint64_t nowTick = GetTickCount64();
            for (auto it = g_ExternalFolderStaging.begin(); it != g_ExternalFolderStaging.end(); ) {
                if (nowTick > it->second.updatedTickMs && (nowTick - it->second.updatedTickMs) > 300000ULL) {
                    it = g_ExternalFolderStaging.erase(it);
                } else {
                    ++it;
                }
            }
            ExternalFolderStagingBuffer buf{};
            buf.volumeKey = volKey;
            buf.syncToken = syncToken;
            buf.desc = desc;
            if (expected > 0) buf.records.reserve(expected);
            buf.updatedTickMs = nowTick;
            g_ExternalFolderStaging[volKey] = std::move(buf);
        }
        outResponse = {{"success", true}, {"volumeKey", volKey}, {"syncToken", syncToken}};
        return true;
    }

    if (act == "folderIndexChunk") {
        const std::string volKey = resolveExternalFolderVolumeKeyFromJson(reqJson);
        const uint64_t syncToken = reqJson.value("syncToken", uint64_t{0});
        if (volKey.empty() || !reqJson.contains("records") || !reqJson["records"].is_array()) {
            outResponse = {{"success", false}, {"error", "invalid folderIndexChunk payload"}};
            return true;
        }
        size_t added = 0;
        {
            std::lock_guard<std::mutex> lk(g_ExternalFolderStagingMutex);
            auto it = g_ExternalFolderStaging.find(volKey);
            if (it == g_ExternalFolderStaging.end() ||
                (syncToken != 0 && it->second.syncToken != syncToken)) {
                outResponse = {{"success", false}, {"error", "staging session not found or token mismatch"}};
                return true;
            }
            auto& dst = it->second.records;
            for (const auto& row : reqJson["records"]) {
                if (dst.size() >= tools3000::service::folder_index::kMaxFolderSnapshotRecords) break;
                FileRecordInit rec{};
                if (parseCompactExternalRecordJson(row, rec)) {
                    dst.push_back(std::move(rec));
                    ++added;
                }
            }
            it->second.updatedTickMs = GetTickCount64();
        }
        outResponse = {{"success", true}, {"volumeKey", volKey}, {"added", added}};
        return true;
    }

    if (act == "folderIndexCommit") {
        const std::string volKey = resolveExternalFolderVolumeKeyFromJson(reqJson);
        const uint64_t syncToken = reqJson.value("syncToken", uint64_t{0});
        if (volKey.empty()) {
            outResponse = {{"success", false}, {"error", "missing volumeKey/rootPath"}};
            return true;
        }
        ExternalFolderStagingBuffer staged{};
        {
            std::lock_guard<std::mutex> lk(g_ExternalFolderStagingMutex);
            auto it = g_ExternalFolderStaging.find(volKey);
            if (it == g_ExternalFolderStaging.end() ||
                (syncToken != 0 && it->second.syncToken != syncToken)) {
                outResponse = {{"success", false}, {"error", "staging session not found or token mismatch"}};
                return true;
            }
            staged = std::move(it->second);
            g_ExternalFolderStaging.erase(it);
        }
        const bool online = reqJson.value("online", staged.desc.online);
        const uint64_t lastSyncEpochSec = reqJson.value("lastSyncEpochSec", staged.desc.lastSyncEpochSec);
        auto parser = findOrCreateExternalFolderParser(ctx, volKey, staged.desc, /*createIfMissing=*/true);
        if (!parser) {
            outResponse = {{"success", false}, {"error", "failed to initialize external folder parser"}};
            return true;
        }
        const bool ok = parser->replaceExternalRecords(std::move(staged.records), online, lastSyncEpochSec);
        if (ok) {
            if (ctx.invalidateContentPlanCache) ctx.invalidateContentPlanCache();
            spdlog::info("Committed external folder index {}: {} records (online={})",
                         volKey, parser->getFileCount(), online ? "true" : "false");
        }
        outResponse = {
            {"success", ok},
            {"volumeKey", volKey},
            {"fileCount", parser->getFileCount()},
            {"online", parser->isExternalOnline()}
        };
        return true;
    }

    if (act == "folderIndexDelta") {
        const std::string volKey = resolveExternalFolderVolumeKeyFromJson(reqJson);
        if (volKey.empty()) {
            outResponse = {{"success", false}, {"error", "missing volumeKey/rootPath"}};
            return true;
        }
        const MftParser::ExternalFolderDescriptor desc =
            parseExternalFolderDescriptor(reqJson, volKey, /*defaultOnline=*/true);
        auto parser = findOrCreateExternalFolderParser(ctx, volKey, desc, !desc.rootPath.empty());
        if (!parser) {
            outResponse = {{"success", false}, {"error", "external folder volume not found"}};
            return true;
        }
        std::vector<uint64_t> deletes;
        if (reqJson.contains("deletes") && reqJson["deletes"].is_array()) {
            deletes.reserve(reqJson["deletes"].size());
            for (const auto& item : reqJson["deletes"]) {
                if (item.is_number_unsigned() || item.is_number_integer()) {
                    deletes.push_back(item.get<uint64_t>());
                }
            }
        }
        std::vector<FileRecordInit> upserts;
        if (reqJson.contains("upserts") && reqJson["upserts"].is_array()) {
            upserts.reserve(reqJson["upserts"].size());
            for (const auto& row : reqJson["upserts"]) {
                FileRecordInit rec{};
                if (parseCompactExternalRecordJson(row, rec)) {
                    upserts.push_back(std::move(rec));
                }
            }
        }
        const size_t mutations = parser->applyExternalDelta(
            deletes, upserts, desc.online, desc.lastSyncEpochSec);
        if (mutations > 0 && ctx.invalidateContentPlanCache) {
            ctx.invalidateContentPlanCache();
        }
        outResponse = {
            {"success", true},
            {"volumeKey", volKey},
            {"mutations", mutations},
            {"fileCount", parser->getFileCount()}
        };
        return true;
    }

    if (act == "folderIndexSetState") {
        const std::string volKey = resolveExternalFolderVolumeKeyFromJson(reqJson);
        if (volKey.empty()) {
            outResponse = {{"success", false}, {"error", "missing volumeKey/rootPath"}};
            return true;
        }
        const MftParser::ExternalFolderDescriptor desc =
            parseExternalFolderDescriptor(reqJson, volKey, /*defaultOnline=*/false);
        auto parser = findOrCreateExternalFolderParser(ctx, volKey, desc, !desc.rootPath.empty());
        if (!parser) {
            outResponse = {{"success", false}, {"error", "external folder volume not found"}};
            return true;
        }
        parser->setExternalOnlineState(
            desc.online,
            desc.lastSyncEpochSec,
            reqJson.value("phase", std::string{}),
            reqJson.value("scannedCount", uint64_t{0}),
            reqJson.value("lastError", std::string{}));
        outResponse = {
            {"success", true},
            {"volumeKey", volKey},
            {"online", parser->isExternalOnline()},
            {"fileCount", parser->getFileCount()}
        };
        return true;
    }

    if (act == "folderIndexRemove") {
        const std::string volKey = resolveExternalFolderVolumeKeyFromJson(reqJson);
        const std::string folderId = reqJson.value("folderId", std::string{});
        {
            std::lock_guard<std::mutex> lk(g_ExternalFolderStagingMutex);
            if (!volKey.empty()) {
                g_ExternalFolderStaging.erase(volKey);
            }
        }
        size_t removedCount = 0;
        if (ctx.parsersMutex && ctx.parsers) {
            std::unique_lock<std::shared_mutex> lock(*ctx.parsersMutex);
            auto it = ctx.parsers->begin();
            while (it != ctx.parsers->end()) {
                if (*it && (*it)->isExternalFolderVolume() &&
                    ((!volKey.empty() && (*it)->getVolumeKey() == volKey) ||
                     (!folderId.empty() && (*it)->getExternalFolderId() == folderId))) {
                    it = ctx.parsers->erase(it);
                    ++removedCount;
                } else {
                    ++it;
                }
            }
        }
        if (removedCount > 0) {
            if (ctx.invalidateContentPlanCache) ctx.invalidateContentPlanCache();
            spdlog::info("Removed external folder index (volumeKey={}, folderId={})", volKey, folderId);
        }
        outResponse = {{"success", true}, {"removed", removedCount}};
        return true;
    }

    if (act == "folderIndexStatus") {
        nlohmann::json list = nlohmann::json::array();
        const auto parsers = ctx.snapshotParsers ? ctx.snapshotParsers() : std::vector<std::shared_ptr<MftParser>>{};
        for (const auto& p : parsers) {
            if (!p || !p->isExternalFolderVolume()) continue;
            list.push_back({
                {"folderId", p->getExternalFolderId()},
                {"volumeKey", p->getVolumeKey()},
                {"rootPath", vm::wideToUtf8(p->getRootPath())},
                {"displayLabel", vm::wideToUtf8(p->getVolumeLabel())},
                {"remoteUnc", vm::wideToUtf8(p->getRemoteUnc())},
                {"isNetworkDrive", p->isNetworkVolume()},
                {"online", p->isExternalOnline()},
                {"phase", p->getExternalPhase()},
                {"fileCount", p->getFileCount()},
                {"scannedCount", p->getScannedRecords()},
                {"lastSyncEpochSec", p->getLastExternalSyncEpochSec()},
                {"lastError", p->getExternalLastError()}
            });
        }
        outResponse = {{"success", true}, {"folders", std::move(list)}};
        return true;
    }

    return false;
}

void selectActiveSearchVolumes(
    const std::vector<std::shared_ptr<MftParser>>& allParsers,
    const std::vector<char>& requestedDrives,
    std::vector<std::shared_ptr<MftParser>>& outActiveVolumes,
    std::vector<char>* outIndexingDrives,
    size_t* outTotalIndexed,
    uint64_t* outCombinedGen) {
    auto driveMatch = [&](char dl) -> bool {
        if (requestedDrives.empty()) return true;
        const char up = vm::toUpperAsciiDrive(dl);
        if (up == 0) return false;
        for (char d : requestedDrives) {
            if (vm::toUpperAsciiDrive(d) == up) return true;
        }
        return false;
    };

    outActiveVolumes.clear();
    outActiveVolumes.reserve(allParsers.size());
    std::vector<std::wstring> localReadyRoots;
    localReadyRoots.reserve(allParsers.size());

    size_t totalIndexed = 0;
    uint64_t combinedGen = 0;

    // 1. 先纳入全部命中的本地非外部卷（MFT / 本地目录挂载卷）
    for (const auto& p : allParsers) {
        if (!p || p->isExternalFolderVolume()) continue;
        if (!driveMatch(p->getHostDriveLetter())) continue;
        if (p->isReadyForQuery()) {
            totalIndexed += p->getFileCount();
            combinedGen += p->getIndexGeneration();
            localReadyRoots.push_back(p->getRootPath());
            outActiveVolumes.push_back(p);
        } else if (outIndexingDrives && p->getDriveLetter() != 0) {
            outIndexingDrives->push_back(p->getDriveLetter());
        }
    }

    // 2. 再纳入外部文件夹卷（映射网络盘 / UNC 网络路径 / 自定义目录）
    for (const auto& p : allParsers) {
        if (!p || !p->isExternalFolderVolume()) continue;
        if (!p->isReadyForQuery()) continue;

        if (p->isNetworkVolume() && p->getDriveLetter() != 0) {
            // 映射网络盘（Z:\）：服从 enabledDrives 筛选（空则全选）
            if (!driveMatch(p->getDriveLetter())) continue;
        } else if (!p->isNetworkVolume()) {
            // 自定义本地目录：若其已被已就绪且选中的本地 NTFS 卷完整覆盖，跳过防结果双倍重复
            bool coveredByLocalVolume = false;
            for (const auto& localRoot : localReadyRoots) {
                if (vm::isPathWithinRoot(p->getRootPath(), localRoot)) {
                    coveredByLocalVolume = true;
                    break;
                }
            }
            if (coveredByLocalVolume) continue;
        }
        // UNC 网络路径（\\server\share）与未被本地 MFT 覆盖的自定义目录始终参与统一搜索
        totalIndexed += p->getFileCount();
        combinedGen += p->getIndexGeneration();
        outActiveVolumes.push_back(p);
    }

    if (outTotalIndexed) *outTotalIndexed = totalIndexed;
    if (outCombinedGen) *outCombinedGen = combinedGen;
}

vp::AggregatedVolumeTelemetry collectAggregatedVolumeTelemetry(
    const std::vector<std::shared_ptr<MftParser>>& parsers,
    const std::vector<std::string>& excludedVolumeKeys,
    bool searchIndexReady) {
    std::vector<vp::VolumeTelemetrySample> samples;
    samples.reserve(parsers.size());
    for (const auto& p : parsers) {
        if (!p || p->isExternalFolderVolume()) continue;
        samples.push_back(vp::VolumeTelemetrySample{
            p->getDriveLetter(), vm::wideToUtf8(p->getVolumeLabel()),
            static_cast<uint8_t>(p->getScanPhase()), p->getFileCount(),
            p->getScannedRecords(), p->getEstimatedRecords(),
            p->getScanStartTickMs(), p->isReadyForQuery(), p->isFallbackDirectoryWalk(),
            vm::wideToUtf8(p->getRootPath()), p->getVolumeKey(),
            vm::wideToUtf8(p->getVolumeGuid()), p->isMountPointVolume()});
    }
    return vp::aggregateVolumeTelemetry(samples, excludedVolumeKeys, GetTickCount64(), searchIndexReady);
}

vp::PartialQueryReadiness evaluateQueryReadinessWithExternal(
    const std::vector<std::shared_ptr<MftParser>>& parsers,
    bool parsersAssembled,
    const std::vector<char>& requestedDrives,
    bool initialWorkersActive) {
    std::vector<vp::VolumeReadinessInfo> infos;
    bool anyExternalReady = false;
    for (const auto& p : parsers) {
        if (!p) continue;
        if (p->isExternalFolderVolume()) {
            if (p->isReadyForQuery()) anyExternalReady = true;
            continue;
        }
        infos.push_back(vp::VolumeReadinessInfo{
            p->getDriveLetter(), p->isReadyForQuery(), !p->isReadyForQuery(),
            p->getHostDriveLetter(), p->getVolumeKey()});
    }
    auto readiness = vp::evaluateQueryReadiness(
        parsersAssembled, infos, requestedDrives, initialWorkersActive);
    if (!readiness.allowQuery && anyExternalReady) {
        readiness.allowQuery = true;
    }
    return readiness;
}

size_t pruneRemovedVolumes(const FolderIndexPipeContext& ctx) {
    if (!ctx.parsersMutex || !ctx.parsers) return 0;
    const DWORD currentMask = GetLogicalDrives();
    std::unordered_set<std::string> liveMountKeys;
    bool queriedMounts = false;
    std::vector<std::shared_ptr<MftParser>> removed;
    {
        std::unique_lock<std::shared_mutex> lock(*ctx.parsersMutex);
        auto it = ctx.parsers->begin();
        while (it != ctx.parsers->end()) {
            bool gone = false;
            if (*it) {
                // 外部网络盘 / UNC / 自定义目录卷遵循 Everything 1.5 离线缓存保留铁律：
                // 断网或盘符临时断开绝不从此列表移除，仅由 UserFolderIndexWorker 显式移除。
                if ((*it)->isExternalFolderVolume()) {
                    ++it;
                    continue;
                }
                const char d = static_cast<char>(std::toupper(static_cast<unsigned char>((*it)->getDriveLetter())));
                if (d >= 'A' && d <= 'Z') {
                    gone = ((currentMask & (1u << (d - 'A'))) == 0u);
                } else if ((*it)->isMountPointVolume()) {
                    if (!queriedMounts) {
                        for (const auto& v : vm::enumerateMountPointFixedVolumes(/*populateStats=*/false)) {
                            liveMountKeys.insert(v.volumeKey);
                        }
                        queriedMounts = true;
                    }
                    gone = (liveMountKeys.find((*it)->getVolumeKey()) == liveMountKeys.end());
                }
            }
            if (gone) {
                if (ctx.unregisterVolumeNotifyKey) {
                    ctx.unregisterVolumeNotifyKey((*it)->getVolumeKey());
                }
                removed.push_back(std::move(*it));
                it = ctx.parsers->erase(it);
            } else {
                ++it;
            }
        }
    }

    for (auto& parser : removed) {
        if (parser) {
            spdlog::info("Pruning unplugged volume {} from active index", parser->getVolumeKey());
            parser->releaseVolumeHandleForRemoval();
            parser->StopListening();
        }
    }
    if (!removed.empty() && ctx.invalidateContentPlanCache) {
        ctx.invalidateContentPlanCache();
    }
    return removed.size();
}

}  // namespace tools3000::service::folder_pipe
