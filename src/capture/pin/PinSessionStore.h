#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinSessionStore.h — 桌面贴图跨重启会话持久化、孤儿清理与多屏安全钳位引擎
//
// 职责:
//   1. 定义贴图会话持久化数据契约（图像 / 透明 PNG / 文本卡片 / GIF 动图 / 分组与窗口状态）
//   2. 原子读写 %LOCALAPPDATA%\Tools3000\pins\session.json 与 pin_*.png / pin_*.gif 载荷
//   3. 每次落盘后自动清理不再被引用的孤儿 pin_* 媒体文件（空会话安全归零，杜绝诈尸复活）
//   4. 提供 600ms 线程池防抖自动保存、增量零重编码缓存、退出前同步终极刷盘与 shuttingDown 守卫
//   5. 提供正交崩溃自动恢复热检查点（crash_recovery/），即便关闭启动恢复，异常崩溃后仍可自动抢救贴图
//   6. 提供启动异步后台解码与主线程无感恢复，以及拔除副屏后的多屏工作区安全坐标钳位
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINSESSIONSTORE_H
#define TOOLS3000_CAPTURE_PINSESSIONSTORE_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/pin/PinGroupManager.h"

#include <windows.h>
#include <opencv2/core.hpp>

#include <cstddef>
#include <cstdint>
#include <filesystem>
#include <functional>
#include <memory>
#include <optional>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace tools3000::capture {

/// 持久化贴图类型
enum class PinSessionItemKind : uint8_t {
    Image = 0,
    Text = 1,
    Gif = 2,
};

/// 单张贴图内容代次指纹（用于判断是否需要重新克隆像素与重新编码落盘）
struct PinSessionContentKey {
    uint32_t contentRevision = 0;
    uint64_t displayGeneration = 0;
    uint64_t contentFingerprint = 0;
    int origWidth = 0;
    int origHeight = 0;
    size_t markupCount = 0;
    bool inverted = false;
    bool grayscale = false;
    std::wstring gifSourcePath;

    bool operator==(const PinSessionContentKey& other) const noexcept {
        return contentRevision == other.contentRevision &&
               displayGeneration == other.displayGeneration &&
               contentFingerprint == other.contentFingerprint &&
               origWidth == other.origWidth &&
               origHeight == other.origHeight &&
               markupCount == other.markupCount &&
               inverted == other.inverted &&
               grayscale == other.grayscale &&
               gifSourcePath == other.gifSourcePath;
    }

    bool operator!=(const PinSessionContentKey& other) const noexcept {
        return !(*this == other);
    }
};

/// 单张持久化贴图完整记录（严格对应 PinWindow 真实可还原属性）
struct PinSessionItem {
    std::string id;
    PinSessionItemKind kind = PinSessionItemKind::Image;
    std::string mediaFile;
    uint32_t contentRevision = 1;

    // 媒体像素/原始字节载荷（保存输入或恢复输出）
    cv::Mat image;
    std::vector<uint8_t> encodedPngBytes;
    std::vector<uint8_t> gifBytes;
    std::wstring gifSourcePath;
    std::vector<cv::Mat> decodedGifFrames;
    std::vector<int> decodedGifDelaysMs;

    // 文本/色卡贴图元数据
    std::string textContentUtf8;
    float cardCornerRadius = 0.0f;

    // 窗口几何与状态
    int x = 0;
    int y = 0;
    int width = 0;
    int height = 0;
    int origWidth = 0;
    int origHeight = 0;
    float scale = 1.0f;
    float opacity = 1.0f;
    int groupId = PinGroupConstants::kUngroupedId;
    bool collapsed = false;
    bool hasUnfoldedRect = false;
    RECT unfoldedRect{0, 0, 0, 0};
    bool clickThrough = false;
    bool alwaysOnTop = true;
    bool shadowEnabled = true;
    std::optional<bool> borderEnabled; // 缺省时（旧会话文件缺失该字段）平滑继承全局边框设置
    bool inverted = false;
    bool grayscale = false;
    bool gifPlaying = true;
    std::string ocrScriptMode;
    std::string noteUtf8;
    uint64_t sourceClipboardItemId = 0;
    std::string imageContentHash;

    // 供后台工作线程将运行期灰度/反色像素还原为可逆原图（零主线程像素遍历开销）
    bool needsPixelNormalization = false;
    cv::Mat rawColorBackup;

    // 供运行期写盘成功后回写增量缓存（仅内存态使用，不序列化到 JSON）
    bool hasContentKey = false;
    PinSessionContentKey contentKey{};
};

/// 完整贴图会话快照
struct PinSessionSnapshot {
    int schemaVersion = 1;
    int activeGroupFilter = PinGroupConstants::kFilterAllGroups;
    bool allHidden = false;
    std::vector<int> createdGroups;
    std::vector<PinSessionItem> items;
};

/// 依赖倒置运行期钩子（由 PinWindow 在初始化时注入，使 PinSessionStore 可脱离 PinWindow.cpp 独立单测）
struct PinSessionHooks {
    std::function<PinSessionSnapshot()> captureSnapshot;
    std::function<void(PinSessionSnapshot&&)> applyRestoredSession;
    std::function<void(std::function<void()>)> postToUiThread;
    /// 可选回调：恢复完成并在主 UI 线程应用后触发（参数：实际恢复张数, 是否来自崩溃自动恢复）
    std::function<void(size_t recoveredCount, bool fromCrashRecovery)> onRestoreCompleted;
};

/// 贴图跨重启会话持久化管理器
class PinSessionStore {
public:
    static constexpr int kSchemaVersion = 1;
    static constexpr size_t kMaxPersistedPins = 50;
    static constexpr uint32_t kDebounceDelayMs = 600;
    static constexpr uint64_t kMaxMediaFileBytes = 64ULL * 1024ULL * 1024ULL; // 64 MiB
    static constexpr const wchar_t* kCrashRecoverySubDirName = L"crash_recovery";

    static PinSessionStore& instance();

    /// 支持独立实例构造（供单元测试完全隔离验证，不影响全局单例与真实用户目录）
    explicit PinSessionStore(std::filesystem::path customSessionDir = {},
                             bool bypassTestModeGate = false);
    ~PinSessionStore();

    PinSessionStore(const PinSessionStore&) = delete;
    PinSessionStore& operator=(const PinSessionStore&) = delete;

    // ── 纯静态协议与算法工具（零全局状态，便于单元测试） ──────────────────

    /// 解析默认贴图持久化目录 (%LOCALAPPDATA%\Tools3000\pins 或便携/测试隔离数据目录)
    static std::filesystem::path resolveDefaultSessionDir();

    /// 解析崩溃自动恢复热检查点目录（<baseSessionDir>\crash_recovery）
    static std::filesystem::path resolveCrashRecoveryDir(const std::filesystem::path& baseSessionDir);

    /// 安全清空目录内的全部托管会话/媒体/临时文件并在目录清空后移除空目录（严防符号链接/重解析点穿越）
    static bool clearDirectoryContentsSafe(const std::filesystem::path& dir);

    /// 生成单调递增且仅含 [a-z0-9_] 的稳定贴图会话 ID
    static std::string generatePinId();

    /// 校验媒体文件名是否为合法的相对安全文件名（严格限定 pin_<safe>.png / pin_<safe>.gif，杜绝路径穿越）
    static bool isSafeMediaFileName(std::string_view fileName) noexcept;

    /// 构造标准媒体文件名 (pin_<safeId>_v<rev>.<ext>)
    static std::string buildMediaFileName(std::string_view pinId,
                                          uint32_t revision,
                                          PinSessionItemKind kind);

    /// 枚举当前全部连接显示器的可用工作区（同时返回主屏工作区）
    static std::vector<RECT> enumerateMonitorWorkAreas(RECT& outPrimaryWorkArea);

    /// 多屏安全边界钳位纯函数：
    /// 若窗口矩形已在任一当前显示器工作区内具备足够可拖拽可见区，则精确保持原坐标；
    /// 否则（如原副屏已拔除）自动将窗口夹回最近可用显示器的工作区内，绝不丢失到屏外。
    static RECT clampRectToAvailableMonitors(const RECT& rawRect,
                                             const std::vector<RECT>& monitorWorkAreas,
                                             const RECT& primaryWorkArea) noexcept;

    /// 同步将贴图会话原子写入指定目录（写入新媒体 -> 原子写入 session.json -> 清理孤儿 pin_* 文件）
    static bool saveSessionToDirectory(const std::filesystem::path& sessionDir,
                                       const PinSessionSnapshot& snapshot,
                                       bool allowMediaReuse = true);

    /// 同步从指定目录加载贴图会话（decodeMedia=true 时解码 PNG 与 GIF 全帧）
    static std::optional<PinSessionSnapshot> loadSessionFromDirectory(
        const std::filesystem::path& sessionDir,
        bool decodeMedia = true);

    /// 判断会话目录中是否存在含非空 items 的有效 session.json（零 OpenCV 依赖，供冷启动快速判定）
    static bool hasNonEmptySessionOnDisk(const std::filesystem::path& sessionDir);

    /// 是否处于自动化测试会话 (TOOLS3000_TEST_MODE=1)
    static bool isAutomatedTestSession() noexcept;

    /// 读取 `/capture/restorePinsOnStartup` 开关（默认 true）
    static bool isStartupRestoreEnabled() noexcept;

    /// 贴图类型与字符串双向转换
    static const char* kindToString(PinSessionItemKind kind) noexcept;
    static PinSessionItemKind parseKind(std::string_view raw) noexcept;

    // ── 运行期会话生命周期与防抖持久化编排 ──────────────────────────────────

    /// 插件初始化时重置停机守卫并绑定 UI 钩子
    void initialize(PinSessionHooks hooks);

    /// 查询给定贴图当前内容是否已落盘为某个安全 mediaFile（命中则 UI 线程无需再克隆像素）
    std::optional<std::pair<std::string, uint32_t>> lookupCachedPersistedMedia(
        const std::string& pinId,
        const PinSessionContentKey& key) const;

    /// 登记贴图已落盘的内容键（供增量复用判定）
    void recordCachedPersistedMedia(const std::string& pinId,
                                    const PinSessionContentKey& key,
                                    const std::string& mediaFile,
                                    uint32_t revision);

    /// 安排 600ms 防抖保存（开启启动恢复时写入主目录；关闭时写入 crash_recovery/ 热检查点）
    void scheduleSave();

    /// 动态响应 `/capture/restorePinsOnStartup` 设置开关变更，安全迁移存活贴图至新目标目录（绝不提前删活跃媒体）
    void onStartupRestoreSettingChanged(bool enabled);

    /// 启动异步后台读取与解码，并在主 UI 线程无感恢复贴图：
    ///   - 启用启动恢复：从主目录恢复 (fromCrashRecovery=false) 并清理陈旧 crash_recovery/
    ///   - 关闭启动恢复且 previousSessionUnclean==true：从 crash_recovery/ 崩溃抢救恢复 (fromCrashRecovery=true)
    ///   - 关闭启动恢复且 previousSessionUnclean==false：静默清理孤儿 crash_recovery/，零诈尸复活
    bool startAsyncRestoreIfEnabled(bool previousSessionUnclean = false);

    /// 供 applyRestoredSession 回调上报实际成功恢复的窗口数量（供 onRestoreCompleted 精确透传）
    void noteAppliedRestoreCount(size_t restoredCount) noexcept;

    /// 供单元测试隔离覆盖当前实例的启动恢复策略（std::nullopt 表示遵循 ConfigManager 全局配置）
    void setStartupRestoreEnabledOverrideForTest(std::optional<bool> enabledOverride) noexcept;

    /// 退出前同步终极刷盘并拉起 shuttingDown 守卫（必须在 PinWindow::closeAll() 之前调用！）：
    ///   - 启用启动恢复：同步落盘主目录并清理陈旧 crash_recovery/
    ///   - 关闭启动恢复：安全清空 crash_recovery/ 确保正常重启桌面干干净净
    void flushSyncAndBeginShutdown();

    /// 标记是否处于停机守卫态（供测试与内部断言）
    bool isShuttingDown() const noexcept;

    /// 标记是否处于启动恢复批处理态（防止恢复期间反向触发写盘风暴）
    bool isRestoring() const noexcept;

    /// 获取本实例生效的持久化目录
    std::filesystem::path effectiveSessionDir() const;

private:
    struct Coordinator;

    void waitForAsyncCallbacks(uint32_t timeoutMs) noexcept;

    std::shared_ptr<Coordinator> m_coord;
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINSESSIONSTORE_H
