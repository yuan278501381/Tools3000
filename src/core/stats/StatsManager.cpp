#include "core/stats/StatsManager.h"
#include "core/config/ConfigManager.h"
#include "core/logger/Logger.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/WinUtils.h"
#include <algorithm>
#include <cstdio>
#include <fstream>
#include <filesystem>
#include <chrono>
#include <iomanip>
#include <limits>
#include <sstream>

namespace tools3000::core {

namespace {

constexpr const char* kFeatureUsageHistoryKey = "_featureUsage";
constexpr const char* kLocalEngagementHistoryKey = "_localEngagement";
constexpr size_t kMaxRetainedFeatureUsageMonths = 24;

// 单一事实源：按 ASCII 字典序严格升序排列的 36 个白名单月活短码（c=4 8 项 + c=5 9 项 + c=6 19 项）
constexpr std::array<std::string_view, 36> kWhitelistedFeatureUsageCodes = {
    "use_backup",
    "use_cap",
    "use_cap_beauty",
    "use_cl",
    "use_cli_mcp",
    "use_clp",
    "use_clp_trash",
    "use_collage",
    "use_dlg",
    "use_draw",
    "use_ev_ipc",
    "use_fl",
    "use_fm_3p",
    "use_gst",
    "use_hc",
    "use_inpaint",
    "use_kc",
    "use_ocr",
    "use_pin",
    "use_pin_live",
    "use_pq",
    "use_pv",
    "use_ql",
    "use_rb",
    "use_rec",
    "use_sch",
    "use_sch_ft",
    "use_sch_pin",
    "use_scroll",
    "use_sp",
    "use_superpanel",
    "use_td",
    "use_te",
    "use_tr",
    "use_tr_win",
    "use_wf",
};

constexpr bool areFeatureCodesStrictlySorted() noexcept {
    for (size_t i = 1; i < kWhitelistedFeatureUsageCodes.size(); ++i) {
        if (!(kWhitelistedFeatureUsageCodes[i - 1] < kWhitelistedFeatureUsageCodes[i])) {
            return false;
        }
    }
    return true;
}
static_assert(areFeatureCodesStrictlySorted(),
              "kWhitelistedFeatureUsageCodes must remain strictly sorted for O(log N) lookup");
static_assert(kWhitelistedFeatureUsageCodes.size() <= 64,
              "kWhitelistedFeatureUsageCodes must fit in 64-bit atomic dedup mask");

int findWhitelistedFeatureIndex(std::string_view featureCode) noexcept {
    const auto it = std::lower_bound(
        kWhitelistedFeatureUsageCodes.begin(),
        kWhitelistedFeatureUsageCodes.end(),
        featureCode);
    if (it != kWhitelistedFeatureUsageCodes.end() && *it == featureCode) {
        return static_cast<int>(it - kWhitelistedFeatureUsageCodes.begin());
    }
    return -1;
}

uint32_t queryCurrentUtcMonthCompactSystem() noexcept {
    SYSTEMTIME st{};
    ::GetSystemTime(&st);
    return static_cast<uint32_t>(st.wYear) * 100u + static_cast<uint32_t>(st.wMonth);
}

std::string formatMonthCompact(uint32_t compact) {
    const unsigned year = compact / 100u;
    const unsigned month = compact % 100u;
    char buf[16]{};
    std::snprintf(buf, sizeof(buf), "%04u-%02u", year, month);
    return std::string(buf);
}

constexpr uint64_t kUtcMonthCacheTtlMs = 60000ULL;

bool isValidMonthKeyFormat(std::string_view monthKey) noexcept {
    if (monthKey.size() != 7 || monthKey[4] != '-') {
        return false;
    }
    for (size_t i = 0; i < monthKey.size(); ++i) {
        if (i == 4) continue;
        if (monthKey[i] < '0' || monthKey[i] > '9') {
            return false;
        }
    }
    const int month = (monthKey[5] - '0') * 10 + (monthKey[6] - '0');
    return month >= 1 && month <= 12;
}

void pruneOldFeatureUsageMonthsLocked(
    std::unordered_map<std::string, std::unordered_map<std::string, uint64_t>>& byMonth) {
    if (byMonth.size() <= kMaxRetainedFeatureUsageMonths) {
        return;
    }
    std::vector<std::string> months;
    months.reserve(byMonth.size());
    for (const auto& [m, _] : byMonth) {
        months.push_back(m);
    }
    std::sort(months.begin(), months.end());
    const size_t removeCount = months.size() - kMaxRetainedFeatureUsageMonths;
    for (size_t i = 0; i < removeCount; ++i) {
        byMonth.erase(months[i]);
    }
}

} // namespace

nlohmann::json DailyStats::toJson() const {
    nlohmann::json j;
    j["totalKeys"] = totalKeys;
    j["leftClicks"] = leftClicks;
    j["rightClicks"] = rightClicks;
    j["mouseDistance"] = mouseDistance;
    j["scrolls"] = scrolls;
    nlohmann::json mapJson = nlohmann::json::object();
    for (const auto& [k, v] : keyMap) {
        mapJson[std::to_string(k)] = v;
    }
    j["keyMap"] = mapJson;
    return j;
}

DailyStats DailyStats::fromJson(const nlohmann::json& j) {
    DailyStats stats;
    stats.totalKeys = j.value("totalKeys", 0ULL);
    stats.leftClicks = j.value("leftClicks", 0ULL);
    stats.rightClicks = j.value("rightClicks", 0ULL);
    stats.mouseDistance = j.value("mouseDistance", 0.0);
    stats.scrolls = j.value("scrolls", 0ULL);
    if (j.contains("keyMap") && j["keyMap"].is_object()) {
        for (auto& [k, v] : j["keyMap"].items()) {
            try {
                const int key = std::stoi(k);
                if (key >= 0 && key <= 511 && v.is_number_unsigned()) {
                    stats.keyMap[key] = v.get<uint64_t>();
                }
            } catch (...) {
                // Skip corrupt individual entries while preserving the day.
            }
        }
    }
    return stats;
}

StatsManager& StatsManager::instance() {
    static StatsManager inst;
    return inst;
}

StatsManager::~StatsManager() {
    shutdown();
}

std::string StatsManager::getCurrentDateStr() const {
    auto now = std::chrono::system_clock::now();
    auto time_t_now = std::chrono::system_clock::to_time_t(now);
    std::tm tm_now{};
    localtime_s(&tm_now, &time_t_now);
    std::ostringstream oss;
    oss << std::put_time(&tm_now, "%Y-%m-%d");
    return oss.str();
}

void StatsManager::initialize() {
    std::lock_guard lifecycleLock(m_lifecycleMutex);
    {
        std::lock_guard lock(m_mutex);
        if (m_initialized.load(std::memory_order_acquire)) return;
        const auto& cfg = ConfigManager::instance();
        m_collectionEnabled.store(
            cfg.get<bool>(kConfigKeyEnabled, kDefaultCollectionEnabled),
            std::memory_order_release);
        m_countKeyRepeat.store(
            cfg.get<bool>(kConfigKeyCountKeyRepeat, kDefaultCountKeyRepeat),
            std::memory_order_release);
        m_currentDate = getCurrentDateStr();
        loadFromFile();
        if (!m_currentDate.empty() && m_localLastActiveDay != m_currentDate) {
            m_localLastActiveDay = m_currentDate;
            ++m_localActiveDays;
            m_dirty = true;
        } else {
            m_dirty = false;
        }
        m_lastSaveTick = GetTickCount64();
        m_initialized.store(true, std::memory_order_release);
    }
    if (m_flushThread.joinable()) {
        m_flushRunning.store(false, std::memory_order_release);
        m_flushCv.notify_all();
        m_flushThread.join();
    }
    m_flushRunning.store(true, std::memory_order_release);
    try {
        m_flushThread = std::thread([this]() { flushLoop(); });
    } catch (const std::exception& e) {
        m_flushRunning.store(false, std::memory_order_release);
        LOG_ERROR("Failed to start stats flush thread: {}", e.what());
    }
    LOG_INFO("按键统计管理器初始化成功, 日期={}", m_currentDate);
}

void StatsManager::shutdown() {
    std::lock_guard lifecycleLock(m_lifecycleMutex);
    if (!m_initialized.load(std::memory_order_acquire) && !m_flushThread.joinable()) return;
    m_flushRunning.store(false, std::memory_order_release);
    m_flushCv.notify_all();
    if (m_flushThread.joinable()) m_flushThread.join();
    if (m_initialized.load(std::memory_order_acquire)) {
        flushPending(true);
        std::lock_guard lock(m_mutex);
        m_initialized.store(false, std::memory_order_release);
    }
    LOG_INFO("按键统计管理器已关闭");
}

void StatsManager::flushForShutdown() {
    if (!m_initialized.load(std::memory_order_acquire)) {
        return;
    }
    flushPending(true);
}

void StatsManager::loadFromFile() {
    m_todayStats = DailyStats();
    m_featureUsageByMonth.clear();
    m_pendingFeatureMask.store(0ULL, std::memory_order_release);
    m_recordedFeatureMask.store(0ULL, std::memory_order_release);
    m_recordedMonthCompact.store(0u, std::memory_order_release);
    m_localActiveDays = 0;
    m_localLastActiveDay.clear();
    m_localCoreActionCount = 0;
    m_pendingCoreActions.store(0ULL, std::memory_order_release);

    std::error_code ec;
    const auto dir = WinUtils::getAppDataDirectory() / L"stats";
    std::filesystem::create_directories(dir, ec);
    if (ec) {
        LOG_ERROR("Failed to create stats directory: {}", ec.message());
        m_historyData = nlohmann::json::object();
        return;
    }
    const auto path = dir / L"stats.json";
    const auto legacyPath = WinUtils::getExeDirectory() / L"data" / L"stats.json";
    if (!std::filesystem::exists(path, ec) && std::filesystem::exists(legacyPath, ec)) {
        ec.clear();
        std::filesystem::copy_file(legacyPath, path,
                                   std::filesystem::copy_options::skip_existing, ec);
        if (ec) LOG_WARN("迁移旧统计文件失败: {}", ec.message());
    }
    ec.clear();
    if (!std::filesystem::exists(path, ec) || ec) {
        m_historyData = nlohmann::json::object();
        return;
    }
    try {
        std::ifstream ifs(path);
        m_historyData = nlohmann::json::parse(ifs);
        if (!m_historyData.is_object()) throw std::runtime_error("统计文件根节点不是对象");
        if (m_historyData.contains(m_currentDate) && m_historyData[m_currentDate].is_object()) {
            m_todayStats = DailyStats::fromJson(m_historyData[m_currentDate]);
        }
        if (m_historyData.contains(kFeatureUsageHistoryKey) &&
            m_historyData[kFeatureUsageHistoryKey].is_object()) {
            for (const auto& [monthKey, monthVal] : m_historyData[kFeatureUsageHistoryKey].items()) {
                if (!isValidMonthKeyFormat(monthKey) || !monthVal.is_object()) {
                    continue;
                }
                auto& bucket = m_featureUsageByMonth[monthKey];
                for (const auto& [code, countVal] : monthVal.items()) {
                    if (!isWhitelistedFeatureUsageCode(code)) {
                        continue;
                    }
                    if (countVal.is_number_unsigned()) {
                        const uint64_t cnt = countVal.get<uint64_t>();
                        if (cnt > 0) {
                            bucket[code] = cnt;
                        }
                    } else if (countVal.is_number_integer()) {
                        const int64_t cnt = countVal.get<int64_t>();
                        if (cnt > 0) {
                            bucket[code] = static_cast<uint64_t>(cnt);
                        }
                    }
                }
                if (bucket.empty()) {
                    m_featureUsageByMonth.erase(monthKey);
                }
            }
            pruneOldFeatureUsageMonthsLocked(m_featureUsageByMonth);
        }
        if (m_historyData.contains(kLocalEngagementHistoryKey) &&
            m_historyData[kLocalEngagementHistoryKey].is_object()) {
            const auto& eng = m_historyData[kLocalEngagementHistoryKey];
            m_localActiveDays = (std::max)(0, eng.value("activeDays", 0));
            m_localLastActiveDay = eng.value("lastActiveDay", std::string{});
            m_localCoreActionCount = eng.value("coreActionCount", 0ULL);
        }
        // 老用户平滑兼容：历史已落盘的自然日记录直接保底计入活跃日数
        int historicalDateDays = 0;
        for (const auto& [dateKey, dayVal] : m_historyData.items()) {
            if (!dateKey.empty() && dateKey[0] != '_' && dayVal.is_object()) {
                ++historicalDateDays;
            }
        }
        if (historicalDateDays > m_localActiveDays) {
            m_localActiveDays = historicalDateDays;
        }
    } catch (const std::exception& e) {
        LOG_ERROR("加载统计数据失败: {}", e.what());
        m_historyData = nlohmann::json::object();
        m_featureUsageByMonth.clear();
    }
    syncCurrentMonthFeatureMaskLocked();
}

bool StatsManager::saveToFile() {
    std::error_code ec;
    auto dir = WinUtils::getAppDataDirectory() / L"stats";
    std::filesystem::create_directories(dir, ec);
    if (ec) {
        LOG_ERROR("保存统计数据失败: {}", ec.message());
        return false;
    }
    auto path = dir / L"stats.json";
    if (!m_historyData.is_object()) {
        m_historyData = nlohmann::json::object();
    }
    if (!m_currentDate.empty()) {
        m_historyData[m_currentDate] = m_todayStats.toJson();
    }

    drainPendingFeatureUsageLocked();
    const uint64_t pendingCore = m_pendingCoreActions.exchange(0ULL, std::memory_order_relaxed);
    if (pendingCore > 0ULL) {
        m_localCoreActionCount += pendingCore;
    }
    if (m_localActiveDays > 0 || m_localCoreActionCount > 0 || !m_localLastActiveDay.empty()) {
        m_historyData[kLocalEngagementHistoryKey] = {
            {"activeDays", m_localActiveDays},
            {"lastActiveDay", m_localLastActiveDay},
            {"coreActionCount", m_localCoreActionCount}
        };
    }
    pruneOldFeatureUsageMonthsLocked(m_featureUsageByMonth);
    if (!m_featureUsageByMonth.empty()) {
        nlohmann::json featureJson = nlohmann::json::object();
        for (const auto& [monthKey, codeMap] : m_featureUsageByMonth) {
            if (!isValidMonthKeyFormat(monthKey) || codeMap.empty()) {
                continue;
            }
            nlohmann::json monthObj = nlohmann::json::object();
            for (const auto& [code, cnt] : codeMap) {
                if (isWhitelistedFeatureUsageCode(code) && cnt > 0) {
                    monthObj[code] = cnt;
                }
            }
            if (!monthObj.empty()) {
                featureJson[monthKey] = std::move(monthObj);
            }
        }
        if (!featureJson.empty()) {
            m_historyData[kFeatureUsageHistoryKey] = std::move(featureJson);
        } else {
            m_historyData.erase(kFeatureUsageHistoryKey);
        }
    } else {
        m_historyData.erase(kFeatureUsageHistoryKey);
    }

    try {
        const std::string payload = m_historyData.dump(2);
        if (!WinUtils::atomicWriteFileWithFlush(path.wstring(), payload)) {
            throw std::runtime_error("替换统计文件失败");
        }
        m_dirty = false;
        return true;
    } catch (const std::exception& e) {
        LOG_ERROR("保存统计数据失败: {}", e.what());
        return false;
    }
}

void StatsManager::checkDateRollover() {
    std::string today = getCurrentDateStr();
    if (today != m_currentDate) {
        m_historyData[m_currentDate] = m_todayStats.toJson();
        bool prevSaved = true;
        // 保存昨天的数据（若有变更）
        if (m_dirty) {
            prevSaved = saveToFile();
        }
        m_currentDate = today;
        m_todayStats = DailyStats(); // 新的一天重置内存
        // 如果文件中已经有今天的数据(比如异常退出再进)，尝试加载
        if (m_historyData.contains(m_currentDate)) {
            m_todayStats = DailyStats::fromJson(m_historyData[m_currentDate]);
        }
        if (!m_currentDate.empty() && m_localLastActiveDay != m_currentDate) {
            m_localLastActiveDay = m_currentDate;
            ++m_localActiveDays;
            m_dirty = true;
        } else {
            m_dirty = !prevSaved;
        }
    }
}

void StatsManager::setCollectionEnabled(bool enabled) noexcept {
    m_collectionEnabled.store(enabled, std::memory_order_release);
}

bool StatsManager::isCollectionEnabled() const noexcept {
    return m_collectionEnabled.load(std::memory_order_acquire);
}

void StatsManager::setCountKeyRepeat(bool enabled) noexcept {
    m_countKeyRepeat.store(enabled, std::memory_order_release);
}

bool StatsManager::isCountKeyRepeat() const noexcept {
    return m_countKeyRepeat.load(std::memory_order_acquire);
}

// 节流保存（关闭统计时在首行无锁短路：零计数、零标脏、零写盘）
void StatsManager::recordKey(int virtualKey) {
    if (!m_collectionEnabled.load(std::memory_order_relaxed)) {
        return;
    }
    m_pendingTotalKeys.fetch_add(1, std::memory_order_relaxed);
    if (virtualKey >= 0 && virtualKey < static_cast<int>(m_pendingKeys.size())) {
        m_pendingKeys[static_cast<size_t>(virtualKey)].fetch_add(1, std::memory_order_relaxed);
    }
}

void StatsManager::recordLeftClick() {
    if (!m_collectionEnabled.load(std::memory_order_relaxed)) {
        return;
    }
    m_pendingLeftClicks.fetch_add(1, std::memory_order_relaxed);
}

void StatsManager::recordRightClick() {
    if (!m_collectionEnabled.load(std::memory_order_relaxed)) {
        return;
    }
    m_pendingRightClicks.fetch_add(1, std::memory_order_relaxed);
}

void StatsManager::recordScroll() {
    if (!m_collectionEnabled.load(std::memory_order_relaxed)) {
        return;
    }
    m_pendingScrolls.fetch_add(1, std::memory_order_relaxed);
}

void StatsManager::recordMouseDistance(double pixels) {
    if (!m_collectionEnabled.load(std::memory_order_relaxed)) {
        return;
    }
    if (pixels > 0.0) m_pendingMouseDistance.fetch_add(pixels, std::memory_order_relaxed);
}

bool StatsManager::isWhitelistedFeatureUsageCode(std::string_view featureCode) noexcept {
    return findWhitelistedFeatureIndex(featureCode) >= 0;
}

std::vector<std::string> StatsManager::whitelistedFeatureUsageCodes() {
    std::vector<std::string> result;
    result.reserve(kWhitelistedFeatureUsageCodes.size());
    for (const auto code : kWhitelistedFeatureUsageCodes) {
        result.emplace_back(code);
    }
    return result;
}

std::string StatsManager::currentUtcMonthKey() {
    return formatMonthCompact(queryCurrentUtcMonthCompactSystem());
}

uint32_t StatsManager::currentUtcMonthCompactCached() noexcept {
    const uint64_t nowTick = ::GetTickCount64();
    const uint64_t lastTick = m_cachedUtcMonthTickMs.load(std::memory_order_relaxed);
    const uint32_t cached = m_cachedUtcMonthCompact.load(std::memory_order_acquire);
    if (cached != 0u && nowTick >= lastTick && (nowTick - lastTick) < kUtcMonthCacheTtlMs) {
        return cached;
    }
    const uint32_t fresh = queryCurrentUtcMonthCompactSystem();
    m_cachedUtcMonthCompact.store(fresh, std::memory_order_release);
    m_cachedUtcMonthTickMs.store(nowTick, std::memory_order_relaxed);
    return fresh;
}

void StatsManager::syncCurrentMonthFeatureMaskLocked() {
    const uint32_t monthCompact = queryCurrentUtcMonthCompactSystem();
    m_cachedUtcMonthCompact.store(monthCompact, std::memory_order_release);
    m_cachedUtcMonthTickMs.store(::GetTickCount64(), std::memory_order_relaxed);

    uint64_t mask = 0ULL;
    const std::string monthKey = formatMonthCompact(monthCompact);
    const auto it = m_featureUsageByMonth.find(monthKey);
    if (it != m_featureUsageByMonth.end()) {
        for (const auto& [code, cnt] : it->second) {
            if (cnt == 0u) continue;
            const int idx = findWhitelistedFeatureIndex(code);
            if (idx >= 0) {
                mask |= (1ULL << static_cast<unsigned>(idx));
            }
        }
    }
    m_recordedFeatureMask.store(mask, std::memory_order_release);
    m_recordedMonthCompact.store(monthCompact, std::memory_order_release);
}

void StatsManager::drainPendingFeatureUsageLocked() {
    const uint64_t pending = m_pendingFeatureMask.exchange(0ULL, std::memory_order_acq_rel);
    if (pending == 0ULL) {
        return;
    }
    const uint32_t monthCompact = queryCurrentUtcMonthCompactSystem();
    const std::string monthKey = formatMonthCompact(monthCompact);
    auto& monthBucket = m_featureUsageByMonth[monthKey];
    bool addedNew = false;
    for (size_t i = 0; i < kWhitelistedFeatureUsageCodes.size(); ++i) {
        if ((pending & (1ULL << i)) == 0ULL) {
            continue;
        }
        auto& counter = monthBucket[std::string(kWhitelistedFeatureUsageCodes[i])];
        if (counter == 0u) {
            counter = 1u;
            addedNew = true;
        }
    }
    if (addedNew) {
        pruneOldFeatureUsageMonthsLocked(m_featureUsageByMonth);
        m_dirty = true;
    }
    syncCurrentMonthFeatureMaskLocked();
}

void StatsManager::recordFeatureUsage(std::string_view featureCode) {
    const int idx = findWhitelistedFeatureIndex(featureCode);
    if (idx < 0) {
        return;
    }
    // 纯本地效率里程碑无锁递增（零锁、零分配、不受键鼠统计开关限制且绝不上传）
    m_pendingCoreActions.fetch_add(1ULL, std::memory_order_relaxed);
    const uint64_t bit = 1ULL << static_cast<unsigned>(idx);
    const uint32_t monthCompact = currentUtcMonthCompactCached();
    // 纳秒级无锁当月去重快路径：同一自然月已登记短码直接返回，零锁竞争、零堆分配、零反复置脏刷盘
    if (m_recordedMonthCompact.load(std::memory_order_acquire) == monthCompact &&
        (m_recordedFeatureMask.load(std::memory_order_acquire) & bit) != 0ULL) {
        return;
    }

    const std::string monthKey = formatMonthCompact(monthCompact);
    std::lock_guard lock(m_mutex);
    auto& monthBucket = m_featureUsageByMonth[monthKey];
    auto& counter = monthBucket[std::string(kWhitelistedFeatureUsageCodes[static_cast<size_t>(idx)])];
    if (counter == 0u) {
        counter = 1u;
        pruneOldFeatureUsageMonthsLocked(m_featureUsageByMonth);
        m_dirty = true;
    }
    if (m_recordedMonthCompact.load(std::memory_order_relaxed) == monthCompact) {
        m_recordedFeatureMask.fetch_or(bit, std::memory_order_release);
    } else {
        syncCurrentMonthFeatureMaskLocked();
    }
}

void StatsManager::recordFeatureUsageLockFree(std::string_view featureCode) noexcept {
    const int idx = findWhitelistedFeatureIndex(featureCode);
    if (idx < 0) {
        return;
    }
    m_pendingCoreActions.fetch_add(1ULL, std::memory_order_relaxed);
    const uint64_t bit = 1ULL << static_cast<unsigned>(idx);
    const uint32_t cachedMonth = m_cachedUtcMonthCompact.load(std::memory_order_acquire);
    if (cachedMonth != 0u &&
        m_recordedMonthCompact.load(std::memory_order_acquire) == cachedMonth &&
        (m_recordedFeatureMask.load(std::memory_order_acquire) & bit) != 0ULL) {
        return;
    }
    if ((m_pendingFeatureMask.load(std::memory_order_relaxed) & bit) != 0ULL) {
        return;
    }
    m_pendingFeatureMask.fetch_or(bit, std::memory_order_release);
}

void StatsManager::recordFeatureUsageForMonth(std::string_view featureCode, std::string_view monthKey) {
    const int idx = findWhitelistedFeatureIndex(featureCode);
    if (idx < 0 || !isValidMonthKeyFormat(monthKey)) {
        return;
    }
    std::lock_guard lock(m_mutex);
    auto& monthBucket = m_featureUsageByMonth[std::string(monthKey)];
    auto& counter = monthBucket[std::string(kWhitelistedFeatureUsageCodes[static_cast<size_t>(idx)])];
    if (counter < (std::numeric_limits<uint64_t>::max)()) {
        ++counter;
    }
    pruneOldFeatureUsageMonthsLocked(m_featureUsageByMonth);
    m_dirty = true;
    if (monthKey == formatMonthCompact(queryCurrentUtcMonthCompactSystem())) {
        syncCurrentMonthFeatureMaskLocked();
    }
}

std::vector<std::string> StatsManager::getMonthlyUsedFeatures(const std::string& monthKey) {
    const std::string resolvedMonth = monthKey.empty() ? currentUtcMonthKey() : monthKey;
    if (!isValidMonthKeyFormat(resolvedMonth)) {
        return {};
    }
    std::vector<std::string> used;
    {
        std::lock_guard lock(m_mutex);
        drainPendingFeatureUsageLocked();
        const auto it = m_featureUsageByMonth.find(resolvedMonth);
        if (it != m_featureUsageByMonth.end()) {
            used.reserve(it->second.size());
            for (const auto& [code, cnt] : it->second) {
                if (cnt > 0 && isWhitelistedFeatureUsageCode(code)) {
                    used.push_back(code);
                }
            }
        }
    }
    std::sort(used.begin(), used.end());
    return used;
}

std::unordered_map<std::string, uint64_t> StatsManager::getAllFeatureUsageCounts(const std::string& monthKey) {
    const std::string resolvedMonth = monthKey.empty() ? currentUtcMonthKey() : monthKey;
    if (!isValidMonthKeyFormat(resolvedMonth)) {
        return {};
    }
    std::lock_guard lock(m_mutex);
    drainPendingFeatureUsageLocked();
    const auto it = m_featureUsageByMonth.find(resolvedMonth);
    if (it == m_featureUsageByMonth.end()) {
        return {};
    }
    return it->second;
}

void StatsManager::clearFeatureUsage(const std::string& monthKey) {
    std::lock_guard lock(m_mutex);
    m_pendingFeatureMask.store(0ULL, std::memory_order_release);
    if (monthKey.empty()) {
        m_featureUsageByMonth.clear();
        m_recordedFeatureMask.store(0ULL, std::memory_order_release);
        m_recordedMonthCompact.store(0u, std::memory_order_release);
    } else {
        m_featureUsageByMonth.erase(monthKey);
        syncCurrentMonthFeatureMaskLocked();
    }
    m_dirty = true;
    if (m_initialized.load(std::memory_order_acquire)) {
        saveToFile();
        m_lastSaveTick = GetTickCount64();
    }
}

DailyStats StatsManager::getTodayStats() {
    flushPending(false);
    std::lock_guard lock(m_mutex);
    checkDateRollover();
    return m_todayStats;
}

nlohmann::json StatsManager::getHistory(int days) {
    days = std::clamp(days, 1, 3660);
    flushPending(false);
    std::lock_guard lock(m_mutex);
    checkDateRollover();
    
    // 为了防止还没 save 的 todayStats 没在 history 里面
    m_historyData[m_currentDate] = m_todayStats.toJson();

    nlohmann::json result = nlohmann::json::object();
    
    // 我们找出最近的 days 天。
    // 计算前推几天
    auto now = std::chrono::system_clock::now();
    for (int i = 0; i < days; ++i) {
        auto time_t_past = std::chrono::system_clock::to_time_t(now - std::chrono::hours(24 * i));
        std::tm tm_past{};
        localtime_s(&tm_past, &time_t_past);
        std::ostringstream oss;
        oss << std::put_time(&tm_past, "%Y-%m-%d");
        std::string dateStr = oss.str();
        
        if (m_historyData.contains(dateStr)) {
            result[dateStr] = m_historyData[dateStr];
        } else {
            result[dateStr] = DailyStats().toJson(); // 空数据
        }
    }
    
    return result;
}

nlohmann::json StatsManager::getTotalStats() {
    flushPending(false);
    std::lock_guard lock(m_mutex);
    checkDateRollover();
    
    // 确保今日数据也计入
    m_historyData[m_currentDate] = m_todayStats.toJson();

    uint64_t totalKeystrokes = 0;
    for (const auto& [dateStr, dailyJson] : m_historyData.items()) {
        if (!dateStr.empty() && dateStr[0] == '_') {
            continue;
        }
        if (!dailyJson.is_object()) {
            continue;
        }
        totalKeystrokes += dailyJson.value("totalKeys", 0ULL);
    }
    
    return {
        {"totalKeystrokes", totalKeystrokes}
    };
}

LocalEngagementSnapshot StatsManager::getLocalEngagementSnapshot() {
    std::lock_guard lock(m_mutex);
    const uint64_t pendingCore = m_pendingCoreActions.exchange(0ULL, std::memory_order_relaxed);
    if (pendingCore > 0ULL) {
        m_localCoreActionCount += pendingCore;
        m_dirty = true;
    }
    LocalEngagementSnapshot snap{};
    snap.activeDays = m_localActiveDays;
    snap.coreActionCount = m_localCoreActionCount;
    snap.lastActiveDay = m_localLastActiveDay;
    return snap;
}

void StatsManager::clearToday() {
    flushPending(false);
    std::lock_guard lock(m_mutex);
    m_todayStats = DailyStats();
    m_dirty = true;
    saveToFile();
    m_lastSaveTick = GetTickCount64();
}

void StatsManager::clearAll() {
    std::lock_guard lock(m_mutex);
    // 先原子清零所有待合并的键鼠计数槽，避免残余增量写回已清空记录
    (void)m_pendingTotalKeys.exchange(0, std::memory_order_relaxed);
    (void)m_pendingLeftClicks.exchange(0, std::memory_order_relaxed);
    (void)m_pendingRightClicks.exchange(0, std::memory_order_relaxed);
    (void)m_pendingScrolls.exchange(0, std::memory_order_relaxed);
    (void)m_pendingMouseDistance.exchange(0.0, std::memory_order_relaxed);
    for (auto& slot : m_pendingKeys) {
        (void)slot.exchange(0, std::memory_order_relaxed);
    }
    m_currentDate = getCurrentDateStr();
    m_todayStats = DailyStats();
    m_historyData = nlohmann::json::object();
    m_dirty = true;
    if (m_initialized.load(std::memory_order_acquire)) {
        saveToFile();
        m_lastSaveTick = GetTickCount64();
    }
}

void StatsManager::flushPending(bool forceSave) {
    std::lock_guard lock(m_mutex);
    if (!m_initialized) return;
    checkDateRollover();

    const uint64_t deltaKeys = m_pendingTotalKeys.exchange(0, std::memory_order_relaxed);
    const uint64_t deltaLeft = m_pendingLeftClicks.exchange(0, std::memory_order_relaxed);
    const uint64_t deltaRight = m_pendingRightClicks.exchange(0, std::memory_order_relaxed);
    const uint64_t deltaScrolls = m_pendingScrolls.exchange(0, std::memory_order_relaxed);
    const double deltaDist = m_pendingMouseDistance.exchange(0.0, std::memory_order_relaxed);

    m_todayStats.totalKeys += deltaKeys;
    m_todayStats.leftClicks += deltaLeft;
    m_todayStats.rightClicks += deltaRight;
    m_todayStats.scrolls += deltaScrolls;
    m_todayStats.mouseDistance += deltaDist;

    bool anyKeyDelta = false;
    for (size_t key = 0; key < m_pendingKeys.size(); ++key) {
        const uint64_t count = m_pendingKeys[key].exchange(0, std::memory_order_relaxed);
        if (count > 0) {
            m_todayStats.keyMap[static_cast<int>(key)] += count;
            anyKeyDelta = true;
        }
    }

    const uint64_t deltaCore = m_pendingCoreActions.exchange(0ULL, std::memory_order_relaxed);
    if (deltaCore > 0ULL) {
        m_localCoreActionCount += deltaCore;
    }
    if (deltaKeys > 0 || deltaLeft > 0 || deltaRight > 0 ||
        deltaScrolls > 0 || deltaDist > 0.0 || anyKeyDelta || deltaCore > 0ULL) {
        m_dirty = true;
    }
    drainPendingFeatureUsageLocked();

    const uint64_t now = GetTickCount64();
    const uint64_t saveIntervalMs = static_cast<uint64_t>(
        currentAdaptiveResourceBudgets().statsSaveIntervalMs);
    if (m_dirty && (forceSave || now - m_lastSaveTick >= saveIntervalMs)) {
        saveToFile();
        m_lastSaveTick = now;
    }
}

void StatsManager::flushLoop() {
    std::unique_lock waitLock(m_flushWaitMutex);
    while (m_flushRunning.load(std::memory_order_acquire)) {
        m_flushCv.wait_for(waitLock, std::chrono::seconds(10),
                          [this]() { return !m_flushRunning.load(std::memory_order_acquire); });
        if (!m_flushRunning.load(std::memory_order_acquire)) break;
        waitLock.unlock();
        flushPending(false);
        waitLock.lock();
    }
}

} // namespace tools3000::core
