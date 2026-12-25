#pragma once

#include "core/utils/Export.h"
#include "core/utils/ReapableThreadSlot.h"
#include "core/Tools3000Version.h"

#include <atomic>
#include <cstdint>
#include <filesystem>
#include <functional>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>
#include <vector>

namespace tools3000::core {

/// 跨主版本/预发布版本启动前自动冷备份结果（保障大重构公测期 100% 无损回滚）
struct PreUpgradeBackupResult {
    bool triggered = false;
    bool created = false;
    std::filesystem::path backupDir;
    size_t copiedFiles = 0;
};

/// 启动期升级更新日志（What's New）展示决策快照
struct ChangelogLaunchDecision {
    bool shouldShow = false;
    bool shouldPersistCurrentVersion = false;
    std::string previousVersion;
    std::string currentVersion;
};

/// UTC 日 / ISO 周 / 月分桶标识（仅存本地日期，零设备 ID）
struct UtcCalendarBuckets {
    std::string day;   // YYYY-MM-DD
    std::string week;  // YYYY-Www (ISO-8601)
    std::string month; // YYYY-MM
};

/// 边缘更新缓存网关请求路径与本地去重提交标记
struct GatewayPingSpec {
    std::string queryPath; // "/v1/latest" 或 "/v1/latest?v=...&d=0|1&w=0|1&m=0|1[&vu=1&pv=...]"
    bool countDay = false;
    bool countWeek = false;
    bool countMonth = false;
    bool countVersionUpgrade = false;  // 同 UTC 日内版本升级净迁移标记 (vu=1，不加 DAU)
    std::string previousDayVersion;    // 同 UTC 日内旧版本号 (pv=X.Y.Z，原子抵消旧版日活桶)
};

/// 槽 2（/v1/env）低熵静态环境粗桶快照（不含任何版本/OS/语言/架构/模块/设备标识）
struct EnvInsightSnapshot {
    std::string diskTopology;  // "ssd" | "hdd" | "mix" | "" (unknown)
    std::string monitorBucket; // "1" | "2" | "3p"
    std::string dpiBucket;     // "100" | "125_150" | "175p"
    std::string ramBucket;     // "le8" | "16" | "32" | "gt32"
    std::string theme;         // "light" | "dark" | "system"
    bool elevated = false;
};

/// 槽 3（/v1/mod）内置模块目录修订号单一事实源（随新增模块/子模块/子功能递增，供服务端分母精准统计零稀释）
inline constexpr int kBuiltinModuleCatalogRev = 6;

struct PrefInsightSnapshot;

/// 更新包下载源并发探测结果（用于双源竞速选源与单元测试）
struct DownloadSourceProbe {
    std::string url;
    bool isMirror = false;
    bool ok = false;
    uint32_t statusCode = 0;
    uint64_t contentLength = 0;
    int64_t latencyMs = 0;
    uint64_t bytesPerSecond = 0;
};

/// 有序更新包下载候选条目
struct DownloadCandidate {
    std::string url;
    bool isMirror = false;
};

/// 槽 3（/v1/mod）稳态内置模块与引擎粗桶快照（满 72h 生效，不含版本/硬件/OS）
struct ModInsightSnapshot {
    std::vector<std::string> enabledModuleCodes; // 白名单短码，已去重排序
    std::string ocrBackend; // "none" | "winml_gpu" | "winml_cpu" | "opencv"
    std::string indexScale; // "off" | "lt500k" | "500k_2m" | "gt2m"
    int catalogRev = kBuiltinModuleCatalogRev; // 内置模块目录修订号（随新增内置模块递增，供服务端分母精准统计）
};

/// Bounded, non-blocking GitHub release checker with verified background auto-download & install.
class TOOLS3000CORE_API UpdateChecker final {
public:
    static UpdateChecker& instance();

    /// Starts a background check. A started check emits `update.result` and `update.state`.
    bool checkAsync(bool force = false);

    /// Starts downloading the latest verified release asset in the background.
    bool downloadUpdateAsync();

    /// Launches the verified downloaded installer or in-place portable updater and exits cleanly.
    bool installDownloadedUpdate(std::string& outError);

    /// Persists the current latestVersion as dismissed and broadcasts badgeVisible = false.
    bool dismissCurrentUpdate();

    /// Clears any persisted dismissed version so update badges can appear again.
    void clearDismissedVersion();

    /// Registers a host callback invoked after a verified updater/installer has started,
    /// allowing the current process to exit gracefully before file replacement begins.
    void setExitForUpdateCallback(std::function<void()> callback);

    /// Registers a host callback to schedule a zero-thread one-shot retry timer (e.g. WM_TIMER)
    /// when background auto-download fails due to transient network outage.
    void setScheduleRetryCallback(std::function<void(uint32_t delayMs)> callback);

    /// Handles periodic timer tick or system resume/unlock: retries pending auto-downloads
    /// independently of the 4h check cooldown, then performs a regular cooldown-gated check.
    void onPeriodicTick(bool isSystemResume = false);

    /// Immediately reacts when user toggles auto-check, auto-download, or Beta channel in Settings.
    void onSettingsChanged(
        bool checkUpdatesEnabled,
        bool autoDownloadEnabled,
        bool channelChanged = false);

    /// Resolves the newest pre-upgrade backup directory under %LOCALAPPDATA%/Tools3000/backups,
    /// falling back to the backups directory itself.
    static std::filesystem::path resolveLatestPreUpgradeBackupDir();

    /// Returns a JSON snapshot string of the latest update & download state.
    std::string getStateJsonString() const;

    /// Returns a verbatim JSON preview of the exact decoupled gateway URLs & state
    /// that this installation would send (for Settings -> General -> Privacy transparency UI).
    /// Strictly read-only: never starts Tools3000_Service.exe or loads OCR models.
    std::string getPrivacyPingPreviewJsonString() const;

    /// Ensures /app/firstSeenUnix is recorded once for 72h steady-state gating.
    void ensureFirstSeenTimestampInitialized();

    /// Evaluates whether the offline What's New changelog modal should open on startup.
    static ChangelogLaunchDecision evaluateChangelogOnStartup(
        std::string_view currentVersion,
        std::string_view lastSeenVersion,
        bool showChangelogOnUpdate);

    /// Initializes in-memory upgrade changelog state once during startup (silent baseline on fresh install).
    void initializeStartupChangelogState();

    /// Returns JSON payload describing current/previous versions and whether What's New should auto-open.
    std::string getChangelogStateJsonString() const;

    /// Persists current version as seen in /app/lastSeenVersion and clears pending upgrade prompt state.
    bool markChangelogSeen();

    /// Returns true if an upgrade was detected on startup and the user has not dismissed What's New yet.
    bool hasPendingUpgradeChangelog() const;

    void shutdown();

    static const char* currentVersion() noexcept;
    static constexpr int64_t SteadyStateMinAgeSeconds = 72LL * 3600LL;
    static constexpr int BuiltinModuleCatalogRev = kBuiltinModuleCatalogRev;
    static UtcCalendarBuckets computeUtcCalendarBuckets(int64_t unixSeconds);
    static bool parseServerUtcBucketsHeader(std::string_view headerValue, UtcCalendarBuckets& outBuckets);
    static std::string classifyWindowsOsClass(
        uint32_t major,
        uint32_t build,
        bool isWorkstation,
        std::string_view productName = {});
    static bool isValidGatewayOsClass(std::string_view osClass) noexcept;
    static bool isExcludedExternalOrVirtualBusType(uint32_t busType) noexcept;
    static bool isDefiniteSsdBusType(uint32_t busType) noexcept;
    static std::string detectDistributionChannel(const std::filesystem::path& exeDir, bool isPortable);
    static std::string normalizeGatewayLangCode(std::string_view rawLangTag);
    static GatewayPingSpec buildGatewayLatestRequest(
        std::string_view currentVersion,
        std::string_view arch,
        std::string_view osClass,
        std::string_view uiLang,
        std::string_view pkgChannel,
        bool allowAnonymousPing,
        const UtcCalendarBuckets& todayBuckets,
        std::string_view lastPingDay,
        std::string_view lastPingWeek,
        std::string_view lastPingMonth,
        std::string_view lastPingDayVersion = {},
        std::string_view osPrimaryLang = {},
        bool receiveBetaUpdates = false);
    static std::string classifyDiskTopology(bool hasSsd, bool hasHdd);
    static std::string classifyMonitorCountBucket(int monitorCount);
    static std::string classifyDpiScaleBucket(int maxDpiPercent);
    static std::string classifyRamBucket(uint64_t totalPhysBytes);
    static std::string classifyIndexScaleBucket(bool searchEnabled, uint64_t totalRecords);
    static std::string normalizeOcrBackendBucket(std::string_view rawBackend);
    static bool isSteadyStateReached(int64_t nowUnix, int64_t firstSeenUnix) noexcept;
    static int64_t steadyStateRemainingSeconds(int64_t nowUnix, int64_t firstSeenUnix) noexcept;
    static int64_t resolveInitialFirstSeenUnix(int64_t nowUnix, int64_t configCreatedUnix) noexcept;
    static std::string buildGatewayEnvRequest(const EnvInsightSnapshot& env, bool allowAnonymousPing);
    static std::string buildGatewayModRequest(
        const ModInsightSnapshot& mod,
        bool allowAnonymousPing,
        bool catalogUpgradeOnly = false);
    static std::string buildGatewayPrefRequest(
        const PrefInsightSnapshot& pref,
        bool allowAnonymousPing);
    /// 检测当前进程是否处于自动化测试、E2E 沙盒或 CI 环境（用于抑制自动外联与匿名计数污染）
    static bool isAutomatedTestEnvironment() noexcept;
    /// 自动检查更新冷却策略单一事实源：
    /// - 上次检查成功：间隔 4 小时（低打扰且快速响应高频发版）；
    /// - 上次检查因断网/异常失败：缩短至 30 分钟短重试，网络恢复后尽快补查。
    static constexpr int64_t AutomaticSuccessIntervalSeconds = 4 * 60 * 60;
    static constexpr int64_t AutomaticFailureRetrySeconds = 30 * 60;
    static constexpr uint32_t PeriodicCheckTickMs = 30 * 60 * 1000;
    static constexpr uint32_t ResumeCheckDelayMs = 20 * 1000;
    static constexpr int MaxAutoDownloadRetries = 4;
    static int64_t computeDownloadRetryDelaySeconds(int consecutiveFailures) noexcept;
    static bool shouldRetryAutoDownload(
        bool autoDownloadEnabled,
        std::string_view status,
        bool hasUpdate,
        bool dismissed,
        int consecutiveFailures,
        int64_t nowUnix,
        int64_t nextRetryUnix,
        bool ignoreBackoff = false) noexcept;
    /// 解析 HTTP 206 Content-Range 响应头（格式: "bytes <start>-<end>/<total>"）
    static bool parseContentRangeHeader(
        std::string_view headerValue,
        uint64_t& outStart,
        uint64_t& outEnd,
        uint64_t& outTotal) noexcept;
    static bool shouldRunAutomaticCheck(
        int64_t nowUnix,
        int64_t lastAttemptUnix,
        int64_t lastSuccessUnix,
        std::string_view currentVersion = {},
        std::string_view lastAttemptVersion = {}) noexcept;
    /// 判断已有 readyToInstall 暂存包面对新一轮后台检查结果时，是否应原样保留旧就绪包（防断网或同版检查破坏就绪态）
    static bool shouldPreserveStagedReadyPackage(
        std::string_view stagedStatus,
        std::string_view stagedVersion,
        std::string_view stagedFilePath,
        std::string_view incomingStatus,
        std::string_view incomingVersion,
        bool incomingHasUpdate);
    /// 强校验边缘网关响应（防域名到期停放页或第三方抢注伪造 JSON，未通过时自动静默回退 GitHub 官方源）
    static bool isTrustedGatewayReleasePayload(std::string_view jsonBody);
    static bool isPreReleaseVersion(std::string_view version) noexcept;
    static bool isNewerVersion(std::string_view candidate, std::string_view current);
    static std::string selectBestReleaseJsonFromList(
        std::string_view releasesArrayJson,
        bool includePreReleases);
    static bool shouldCreatePreUpgradeBackup(
        std::string_view previousVersion,
        std::string_view currentVersion) noexcept;
    static PreUpgradeBackupResult ensurePreUpgradeSafetyBackup(
        const std::filesystem::path& dataRoot,
        std::string_view previousVersion,
        std::string_view currentVersion);
    static bool isTrustedReleaseDownloadUrl(std::string_view url) noexcept;
    static bool isOfficialGitHubDownloadUrl(std::string_view url) noexcept;
    static bool isTrustedMirrorDownloadUrl(std::string_view url) noexcept;
    static std::string buildCandidateMirrorDownloadUrl(
        std::string_view releaseTag,
        std::string_view assetName);
    static std::vector<DownloadCandidate> rankDownloadCandidates(
        std::string_view officialUrl,
        std::string_view mirrorUrl,
        bool mirrorEnabled,
        const std::vector<DownloadSourceProbe>& probes = {});
    static bool verifyDownloadedAssetIntegrity(
        const std::filesystem::path& filePath,
        std::string_view assetName,
        std::string_view expectedSha256Hex,
        bool requireAuthenticodeForExe,
        std::string& outFailReason);
    /// 新版单调信任棘轮校验（支持 Ed25519 发布清单签名 + 公信 CA 防降级 + 确定性熔断判定 + .sig 瞬态超时保包）
    static bool verifyDownloadedAssetWithPolicy(
        const std::filesystem::path& filePath,
        std::string_view assetName,
        std::string_view expectedSha256Hex,
        bool requireSignature,
        bool ed25519SigPresent,
        bool ed25519SigValid,
        std::string_view ed25519FailReason,
        std::string& outFailReason,
        std::string& outDetail,
        bool& outTerminalFailure,
        std::string* outTrustMode = nullptr,
        const std::filesystem::path& referenceHostPath = {},
        bool ed25519SigFetchTransientFailure = false,
        bool* outPreserveDownloadedAsset = nullptr);
    static std::string parseReleaseTagFromRedirectLocation(std::string_view location);
    static std::string parseLatestVersionFromScoopManifest(std::string_view manifestJson);
    static std::string buildStandardReleaseAssetName(std::string_view version, bool portableMode, bool arm64);
    static std::string extractExpectedSha256ForAsset(std::string_view sha256SumsBody, std::string_view assetName);
    static std::string formatReleaseNotesSummary(std::string_view rawNotes, size_t maxBytes = 600);
    static bool isInnoInstalledDirectory(const std::filesystem::path& exeDir) noexcept;
    static bool canWriteToDirectory(const std::filesystem::path& dir) noexcept;
    static bool isPortableDirectory(const std::filesystem::path& exeDir) noexcept;
    static std::wstring buildInstallerParameters();
    static std::wstring buildInstallerParametersForDir(const std::filesystem::path& installDir);
    static std::wstring buildPortableUpdaterScript(
        const std::filesystem::path& zipPath,
        const std::filesystem::path& targetDir,
        const std::filesystem::path& logFilePath,
        uint32_t parentPid,
        bool relaunchAfterUpdate = true);
    static bool launchPortableInPlaceUpdater(
        const std::filesystem::path& zipPath,
        const std::filesystem::path& targetDir,
        uint32_t parentPid,
        std::string& outError,
        bool relaunchAfterUpdate = true,
        std::filesystem::path* outScriptPath = nullptr);

private:
    struct UpdateStateSnapshot {
        std::string status = "idle"; // idle | checking | available | downloading | readyToInstall | upToDate | unavailable | error
        bool hasUpdate = false;
        bool isPortable = false;
        std::string currentVersion = UpdateChecker::currentVersion();
        std::string latestVersion;
        std::string releaseUrl;
        std::string releaseNotes;
        std::string assetName;
        std::string downloadUrl;
        std::string mirrorDownloadUrl;
        std::string checksumUrl;
        uint64_t assetSize = 0;
        uint64_t downloadedBytes = 0;
        int progress = 0;
        std::string downloadedFilePath;
        std::string error;
        std::string verificationDetail;
        bool manualUpgradeRecommended = false;
        std::string blockedLatestVersion;
        std::string blockedLatestReleaseUrl;
        bool rolloutActive = false;
        int rolloutPercent = 0;
        bool rolloutHalted = false;
        std::string stableLatestVersion;
        std::string stableReleaseUrl;
    };

    UpdateChecker() = default;
    ~UpdateChecker();
    UpdateChecker(const UpdateChecker&) = delete;
    UpdateChecker& operator=(const UpdateChecker&) = delete;

    static bool fetchSmallHttpsText(
        std::string_view url,
        std::stop_token stopToken,
        std::mutex& reqMutex,
        void*& activeReqSlot,
        std::string& outBody,
        DWORD* outHttpStatus = nullptr,
        int timeoutMs = 8000);
    static void ensureAuthoritativeReleaseManifest(
        struct AuthoritativeManifestState& state,
        std::string_view officialChecksumUrl,
        std::string_view targetVersion,
        std::string_view assetName,
        bool mirrorEnabled,
        bool preferMirrorFirst,
        std::stop_token stopToken,
        std::mutex& reqMutex,
        void*& activeReqSlot);
    static void ensureManifestWithTestHooks(
        struct AuthoritativeManifestState& state,
        std::string_view officialChecksumUrl,
        std::string_view targetVersion,
        std::string_view assetName,
        bool mirrorEnabled,
        bool preferMirrorFirst,
        std::stop_token stopToken,
        std::mutex& reqMutex,
        void*& activeReqSlot);
    std::string buildStateJsonStringLocked(
        bool& outReadyToInstall,
        bool& outDismissed,
        bool& outBadgeVisible) const;
    void workerMain(std::stop_token stopToken, bool autoDownloadIfAvailable, bool isForcedCheck);
    void sendDecoupledMonthlyInsights(std::stop_token stopToken, const UtcCalendarBuckets& todayBuckets);
    void downloadWorkerMain(std::stop_token stopToken, bool isAutoTriggered, bool shadowSupersede);
    bool startDownloadInternal(bool isAutoTriggered, bool shadowSupersede = false);
    void broadcastStateLocked(bool emitLegacyResult, bool emitToast);

    std::mutex m_workerMutex;
    std::mutex m_requestMutex;
    mutable std::mutex m_stateMutex;
    ReapableThreadSlot m_worker;
    ReapableThreadSlot m_downloadWorker;
    void* m_activeRequest = nullptr;
    void* m_activeDownloadRequest = nullptr;
    UpdateStateSnapshot m_state;
    std::optional<UpdateStateSnapshot> m_shadowPendingRelease;
    bool m_pendingUpgradeChangelog = false;
    std::string m_changelogPreviousVersion;
    std::function<void()> m_exitForUpdateCallback;
    std::function<void(uint32_t)> m_scheduleRetryCallback;
    int m_autoDownloadFailures = 0;
    int64_t m_nextAutoDownloadRetryUnix = 0;
    std::string m_downloadRetryVersion;
    std::string m_terminalFailVersion;
    std::string m_terminalFailSha256;
    std::string m_terminalFailError;
    std::string m_terminalFailDetail;
    std::atomic<bool> m_busy{false};
    std::atomic<bool> m_inPostCheckInsights{false};
    std::atomic<bool> m_downloading{false};
    std::atomic<bool> m_launchingInstaller{false};
    std::atomic<bool> m_stopping{false};
};

}  // namespace tools3000::core
