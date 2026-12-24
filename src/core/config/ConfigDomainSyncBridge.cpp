// ─────────────────────────────────────────────────────────────────────────────
// ConfigDomainSyncBridge.cpp — 配置层自动脏域合并同步桥实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/config/ConfigDomainSyncBridge.h"
#include "core/config/ConfigManager.h"

#include <array>
#include <utility>

namespace tools3000::core {

namespace {

struct DomainPrefixMapping {
    std::string_view prefix;
    std::string_view domain;
};

// 全仓 25 个设置同步领域前缀映射单一事实源（含历史/大小写/子模块别名收敛）
constexpr std::array<DomainPrefixMapping, 32> kDomainPrefixTable = {{
    {"capture",          "capture"},
    {"screenshot",       "capture"},
    {"recording",        "recording"},
    {"ocr",              "ocr"},
    {"translate",        "translate"},
    {"search",           "search"},
    {"dialog",           "dialog"},
    {"clipboard",        "clipboard"},
    {"keycast",          "keycast"},
    {"spotlight",        "spotlight"},
    {"screenAnnotator",  "screenAnnotator"},
    {"picasa",           "picasa"},
    {"picasa_viewer",    "picasa"},
    {"quickLook",        "quicklook"},
    {"quicklook",        "quicklook"},
    {"hotkeys",          "hotkeys"},
    {"general",          "general"},
    {"fileLocksmith",    "file_locksmith"},
    {"keyboardRemapper", "keyboard_remapper"},
    {"capsLayer",        "keyboard_remapper"},
    {"mouseRemapper",    "mouse_remapper"},
    {"windowManager",    "window_manager"},
    {"textExpander",     "text_expander"},
    {"gesture",          "gesture"},
    {"hotCorner",        "hotcorner"},
    {"hotcorner",        "hotcorner"},
    {"remote",           "remote"},
    {"remote_boost",     "remote"},
    {"plugins",          "plugins"},
    {"backup",           "backup"},
    {"workflows",        "workflows"},
    {"superPanel",       "workflows"},
}};

bool isIgnoredInternalPrefix(std::string_view firstSegment, std::string_view normalized) noexcept {
    if (firstSegment == "onboarding" ||
        firstSegment == "stats" ||
        firstSegment == "windowPlacement" ||
        firstSegment == "history") {
        return true;
    }
    if (normalized == "app/onboardingCompleted" || firstSegment == "app") {
        return true;
    }
    return false;
}

}  // namespace

ConfigDomainSyncBridge::ConfigDomainSyncBridge() = default;

ConfigDomainSyncBridge::~ConfigDomainSyncBridge() {
    stop();
}

ConfigDomainSyncBridge& ConfigDomainSyncBridge::instance() {
    static ConfigDomainSyncBridge inst;
    return inst;
}

std::string_view ConfigDomainSyncBridge::mapConfigKeyToSyncDomain(std::string_view key) noexcept {
    if (key.empty()) {
        return {};
    }
    if (key == "*") {
        return "*";
    }

    std::string_view normalized = key;
    while (!normalized.empty() && normalized.front() == '/') {
        normalized.remove_prefix(1);
    }
    if (normalized.empty()) {
        return {};
    }
    if (normalized == "*") {
        return "*";
    }

    const std::size_t slashPos = normalized.find('/');
    const std::string_view firstSegment =
        (slashPos == std::string_view::npos) ? normalized : normalized.substr(0, slashPos);
    if (firstSegment.empty() || isIgnoredInternalPrefix(firstSegment, normalized)) {
        return {};
    }

    for (const auto& entry : kDomainPrefixTable) {
        if (firstSegment == entry.prefix) {
            return entry.domain;
        }
    }
    return {};
}

void ConfigDomainSyncBridge::start(ScheduleFlushFn scheduleFlush,
                                   IsConsumerActiveFn isConsumerActive,
                                   EmitDomainsFn emitDomains) {
    std::lock_guard lifecycleLock(m_lifecycleMutex);

    // 若已启动，先在未持有 m_stateMutex 的前提下安全退订并排空在途回调，杜绝锁序反转死锁
    size_t oldSubId = 0;
    {
        std::lock_guard stateLock(m_stateMutex);
        oldSubId = m_subId;
        m_subId = 0;
        m_active = false;
    }
    if (oldSubId != 0) {
        ConfigManager::instance().removeOnChange(oldSubId);
    }

    {
        std::lock_guard stateLock(m_stateMutex);
        m_pendingDomains.clear();
        m_flushScheduled = false;
        m_wildcardPending = false;
        m_scheduleFlush = std::move(scheduleFlush);
        m_isConsumerActive = std::move(isConsumerActive);
        m_emitDomains = std::move(emitDomains);
        m_active = true;
    }

    const size_t newSubId = ConfigManager::instance().onChange(
        [this](const std::string& key) {
            this->onConfigKeyChanged(key);
        });

    {
        std::lock_guard stateLock(m_stateMutex);
        m_subId = newSubId;
    }
}

void ConfigDomainSyncBridge::stop() {
    std::lock_guard lifecycleLock(m_lifecycleMutex);

    size_t subIdToRemove = 0;
    {
        std::lock_guard stateLock(m_stateMutex);
        subIdToRemove = m_subId;
        m_subId = 0;
        m_active = false;
    }

    if (subIdToRemove != 0) {
        ConfigManager::instance().removeOnChange(subIdToRemove);
    }

    ScheduleFlushFn oldSchedule;
    IsConsumerActiveFn oldConsumerActive;
    EmitDomainsFn oldEmit;
    {
        std::lock_guard stateLock(m_stateMutex);
        m_pendingDomains.clear();
        m_flushScheduled = false;
        m_wildcardPending = false;
        oldSchedule = std::move(m_scheduleFlush);
        oldConsumerActive = std::move(m_isConsumerActive);
        oldEmit = std::move(m_emitDomains);
    }
}

void ConfigDomainSyncBridge::onConfigKeyChanged(std::string_view key) {
    const std::string_view domain = mapConfigKeyToSyncDomain(key);
    if (domain.empty()) {
        return;
    }

    IsConsumerActiveFn consumerActiveFn;
    {
        std::lock_guard stateLock(m_stateMutex);
        if (!m_active) {
            return;
        }
        consumerActiveFn = m_isConsumerActive;
    }

    if (consumerActiveFn && !consumerActiveFn()) {
        return;
    }

    ScheduleFlushFn scheduleFn;
    {
        std::lock_guard stateLock(m_stateMutex);
        if (!m_active) {
            return;
        }
        if (domain == "*") {
            m_wildcardPending = true;
            m_pendingDomains.clear();
        } else if (!m_wildcardPending) {
            m_pendingDomains.emplace(domain);
        }
        if (!m_flushScheduled) {
            m_flushScheduled = true;
            scheduleFn = m_scheduleFlush;
        }
    }

    if (scheduleFn) {
        scheduleFn();
    }
}

void ConfigDomainSyncBridge::flushPending() {
    std::vector<std::string> domains;
    IsConsumerActiveFn consumerActiveFn;
    EmitDomainsFn emitFn;
    {
        std::lock_guard stateLock(m_stateMutex);
        m_flushScheduled = false;
        if (!m_active) {
            m_pendingDomains.clear();
            m_wildcardPending = false;
            return;
        }
        if (m_wildcardPending) {
            domains.emplace_back("*");
            m_wildcardPending = false;
            m_pendingDomains.clear();
        } else if (!m_pendingDomains.empty()) {
            domains.assign(m_pendingDomains.begin(), m_pendingDomains.end());
            m_pendingDomains.clear();
        }
        consumerActiveFn = m_isConsumerActive;
        emitFn = m_emitDomains;
    }

    if (domains.empty() || !emitFn) {
        return;
    }
    if (consumerActiveFn && !consumerActiveFn()) {
        return;
    }
    emitFn(domains);
}

}  // namespace tools3000::core
