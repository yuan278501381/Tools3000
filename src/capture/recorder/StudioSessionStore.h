#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// StudioSessionStore.h — 录屏演播室工程自动保存与崩溃/驱动重置无损恢复引擎
//
// 职责:
//   1. 定义 StudioRecoverySession 数据契约，复用 StudioExportWorker 的 SSOT JSON 编解码
//   2. 原子读写 %LOCALAPPDATA%\Tools3000\studio_recovery\session.t3kstudio.json
//   3. 提供 500ms 线程池防抖异步落盘（高频拖拽 0ms UI 阻塞）与即刻落盘检查点
//   4. 加载时自动校验 Schema / 7 天有效期 / 16 MiB 上界 / 原片 MP4 存活，异常/过期自动静默清理
//   5. 显式导出、保留原片或丢弃关闭时立即清除恢复点；异常崩溃/驱动重置/未关闭重启后无缝恢复
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_STUDIOSESSIONSTORE_H
#define TOOLS3000_CAPTURE_STUDIOSESSIONSTORE_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/recorder/StudioTimeline.h"
#include "capture/recorder/StudioVideoCompositor.h"

#include <cstdint>
#include <filesystem>
#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <vector>

namespace tools3000::capture {

/// 录屏演播室崩溃恢复工程完整快照
struct StudioRecoverySession {
    int schemaVersion = 1;
    std::string rawVideoPathUtf8;
    int bitrateMbps = 12;
    double recordedDurationSec = 0.0;
    double playheadKeptSec = 0.0;
    int64_t savedAtEpochSec = 0;
    int recoveryAttemptCount = 0;             // 连续自动恢复未达稳态计数（毒丸熔断器）
    int64_t lastRecoveryAttemptEpochSec = 0;  // 最近一次自动恢复尝试时间戳
    StudioRenderConfig config{};
    StudioTimelineData timeline{};
    std::vector<StudioVideoClip> videoClips;
    StudioExportOptions exportOpts{};
};

/// 启动自动恢复毒丸熔断器判定结论
enum class StudioRecoveryGateDecision {
    NoSession = 0,        // 不存在有效可恢复会话
    ProceedRecovery = 1,  // 允许本次恢复（已将 recoveryAttemptCount+1 原子落盘）
    Quarantined = 2,      // 连续未稳态崩溃次数达到上限，已隔离至 quarantine/（原片 MP4 完好保留）
};

/// 启动自动恢复门禁执行结果
struct StudioRecoveryGateResult {
    StudioRecoveryGateDecision decision = StudioRecoveryGateDecision::NoSession;
    std::optional<StudioRecoverySession> session;
    std::filesystem::path quarantinedSessionPath;
    std::string preservedRawVideoPathUtf8;
    int previousAttemptCount = 0;
};

/// 录屏演播室工程自动保存与崩溃恢复存储引擎
class StudioSessionStore {
public:
    static constexpr int kSchemaVersion = 1;
    static constexpr uint32_t kDebounceDelayMs = 500;
    static constexpr int64_t kMaxRecoveryAgeSeconds = 7LL * 24LL * 3600LL;
    static constexpr uint64_t kMaxSessionFileBytes = 16ULL * 1024ULL * 1024ULL;
    static constexpr int kMaxRecoveryAttemptsBeforeQuarantine = 2;
    static constexpr uint32_t kRecoveryStabilityConfirmDelayMs = 4000;
    static constexpr const wchar_t* kRecoveryDirName = L"studio_recovery";
    static constexpr const wchar_t* kQuarantineDirName = L"quarantine";
    static constexpr const wchar_t* kSessionFileName = L"session.t3kstudio.json";

    static StudioSessionStore& instance();

    /// 支持独立隔离目录构造（供单元测试完全隔离，不触碰全局单例与真实用户目录）
    explicit StudioSessionStore(std::filesystem::path customDir = {},
                                bool bypassTestModeGate = false);
    ~StudioSessionStore();

    StudioSessionStore(const StudioSessionStore&) = delete;
    StudioSessionStore& operator=(const StudioSessionStore&) = delete;

    // ── 静态纯函数与确定性磁盘 I/O（零全局状态，供单测直接调用） ───────────

    static std::filesystem::path resolveDefaultRecoveryDir();
    static std::filesystem::path sessionFilePathForDirectory(const std::filesystem::path& dir);
    static std::filesystem::path quarantineDirectoryFor(const std::filesystem::path& dir);
    static int64_t currentEpochSeconds() noexcept;
    static bool isAutomatedTestSession() noexcept;

    /// 复用 StudioExportWorker SSOT Codec 序列化 / 反序列化恢复工程 JSON
    static std::string serializeSessionJson(const StudioRecoverySession& session);
    static bool deserializeSessionJson(const std::string& jsonText, StudioRecoverySession& outSession);

    /// 原子落盘 session.t3kstudio.json（临时文件 + FlushFileBuffers + MoveFileExW 替换）
    static bool saveSessionToDirectory(const std::filesystem::path& dir,
                                       const StudioRecoverySession& session);

    /// 读取并校验恢复工程（Schema / 体积 / 有效期 / 原片 MP4 存活）；失效且 autoCleanInvalid=true 时静默清理
    static std::optional<StudioRecoverySession> loadRecoverableSessionFromDirectory(
        const std::filesystem::path& dir,
        int64_t nowEpochSec = 0,
        bool autoCleanInvalid = true);

    /// 将毒丸 session.t3kstudio.json 原子隔离至 studio_recovery/quarantine/（严禁删除原始 MP4）
    static bool quarantinePoisonSessionInDirectory(
        const std::filesystem::path& dir,
        int64_t nowEpochSec = 0,
        std::filesystem::path* outQuarantinedPath = nullptr);

    /// 启动恢复毒丸熔断器入口：
    /// - 若 recoveryAttemptCount >= 2：立刻触发熔断将毒丸会话移入 quarantine/，完好保留原片 MP4
    /// - 若 recoveryAttemptCount < 2：在加载渲染之前同步将 attempt+1 原子落盘后放行本次恢复
    static StudioRecoveryGateResult beginRecoveryAttemptFromDirectory(
        const std::filesystem::path& dir,
        int64_t nowEpochSec = 0,
        bool autoCleanInvalid = true);

    /// 演播室恢复后稳定运行达成稳态确认：将 recoveryAttemptCount 复位清零并原子落盘
    static bool markRecoveryStableInDirectory(const std::filesystem::path& dir, int64_t nowEpochSec = 0);

    /// 零媒体解码极速检测目录中是否存在有效可恢复工程
    static bool hasRecoverableSessionOnDisk(const std::filesystem::path& dir,
                                            int64_t nowEpochSec = 0);

    /// 清理目录中的恢复文件及残留 .tmp 临时文件
    static void clearRecoveryDirectory(const std::filesystem::path& dir);

    // ── 运行期自动保存与生命周期管理 ────────────────────────────────────────

    std::filesystem::path effectiveRecoveryDir() const;

    std::optional<StudioRecoverySession> loadRecoverableSession(
        int64_t nowEpochSec = 0,
        bool autoCleanInvalid = true) const;

    StudioRecoveryGateResult beginRecoveryAttempt(
        int64_t nowEpochSec = 0,
        bool autoCleanInvalid = true);

    bool markRecoveryStable(int64_t nowEpochSec = 0);

    bool hasRecoverableSession(int64_t nowEpochSec = 0) const;

    /// 立即同步写入最新检查点（用于会话打开初始检查点与停机前刷盘）
    void saveImmediate(const StudioRecoverySession& session);

    /// 500ms 线程池防抖异步落盘（高频拖拽合并为单次后台写盘，零 UI 阻塞）
    void scheduleDebouncedSave(std::function<std::optional<StudioRecoverySession>()> captureSnapshotFn);

    /// 安全取消在途防抖并删除恢复文件（用于导出完成、保留原片或丢弃关闭）
    void clearActiveRecovery();

    /// 安全取消并排空线程池定时器与后台写盘任务（保留最新已落盘恢复文件供重启恢复）
    void shutdown();

private:
    struct Coordinator;

    void cancelPendingTimerAndQueueLockedOutside() noexcept;
    void waitForAsyncCallbacks(uint32_t timeoutMs) noexcept;

    std::shared_ptr<Coordinator> m_coord;
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_STUDIOSESSIONSTORE_H
