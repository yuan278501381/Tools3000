#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ClipboardManager.h — 原生 Win32 事件驱动剪贴板监听与 Rust 持久化桥接中枢
//
// 核心架构:
//   1. 0% CPU 闲置监听 (HWND_MESSAGE + AddClipboardFormatListener)；
//   2. 严格遵守 Windows 官方隐私标志 (ExcludeClipboardContentFromMonitorProcessing /
//      CanIncludeInClipboardHistory == 0 / Clipboard Viewer Ignore) + 进程名黑名单；
//   3. 微秒级读取剪贴板立即释放锁，图片编码/去重/持久化全部下沉至单后台工作线程，
//      0ms Ctrl+C 与 RDP 延迟；
//   4. 存储/检索/去重/置顶保护全部委托至纯 Rust 静态库 tools3000_clipboard_rs.lib。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CLIPBOARD_CLIPBOARDMANAGER_H
#define TOOLS3000_CLIPBOARD_CLIPBOARDMANAGER_H

#include "clipboard/PasteQueueEngine.h"
#include "core/backup/ConfigBackupTypes.h"

#include <windows.h>
#include <nlohmann/json.hpp>

#include <algorithm>
#include <array>
#include <atomic>
#include <cctype>
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <filesystem>
#include <functional>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace tools3000::clipboard {

struct SourceAppMetadata {
    std::string displayName;
    std::string iconDataUrl;
    std::string exePath;
};

inline constexpr int kMinClipboardMaxItems = 20;
inline constexpr int kMaxClipboardMaxItems = 5000;
inline constexpr int kDefaultClipboardMaxItems = 5000;
inline constexpr int kDefaultClipboardTrashRetentionDays = 7;
inline constexpr int kMaxClipboardTrashRetentionDays = 30;
inline constexpr int kDefaultClipboardTrashMaxItems = 100;

struct ClipboardSettings {
    bool enabled = true;
    std::string hotkey = "Alt+V";
    int maxItems = kDefaultClipboardMaxItems;
    int maxDays = 30;
    int trashRetentionDays = kDefaultClipboardTrashRetentionDays;
    int maxImageMb = 16;
    bool autoPaste = true;
    bool plainTextByDefault = false;
    bool captureImages = true;
    bool captureFiles = true;
    bool dedupEnabled = true;
    bool promoteOnPaste = false;
    bool hidePinnedInOtherCategories = false;
    bool hideOnBlur = true;
    bool hideOnPaste = true;
    bool hideOnPin = true;
    bool keepOpenAfterDrag = true;
    bool singleClickPaste = false;
    bool autoFocusSearchOnShow = false;
    /// 历史列表显示密度: "comfortable" (舒适卡片 116px) | "standard" (标准双行 68px) | "compact" (紧凑单行 34px)
    std::string listDensity = "comfortable";
    /// 是否按分类独立记忆列表密度（#450 方案 B：默认关闭全局统一；开启后 6 个分类各自独立记忆）
    bool rememberDensityPerCategory = false;
    /// 首次切换列表密度时的分栏记忆微引导是否已毕业（不再弹出）
    bool densityScopeHintDismissed = false;
    /// 按分类独立记忆的列表密度覆盖表（白名单键: all/pinned/text/image/files/color，值: comfortable/standard/compact）
    std::unordered_map<std::string, std::string> listDensityByCategory;
    /// 是否显示右侧预览详情面板（默认开启；关闭后以单栏高密度呈现，且支持拉窄至 380px）
    bool showPreviewPane = true;
    /// 一键简洁模式（默认关闭；开启后隐藏分类栏、分组栏、预览栏与底栏提示，仅留搜索框与纯列表）
    bool minimalMode = false;
    /// 卡片悬停窗外放大预览策略 (#160): "off" | "single_only" (推荐默认，仅单栏/极简模式) | "always"
    std::string hoverPreviewMode = "single_only";
    /// 窗口位置模式: "follow_mouse" (跟随光标位置) | "center" (当前显示器居中) | "remember_last" (记住上次位置与大小) | "fixed" (固定位置与大小)
    std::string windowPositionMode = "follow_mouse";
    int windowWidthDip = 760;
    /// 单栏/极简模式独立记忆宽度 (DIP, 380..1200, 默认 420，#159)
    int singlePaneWidthDip = 420;
    /// 双栏预览模式独立记忆宽度 (DIP, 560..2400, 默认 760，#159)
    int splitPaneWidthDip = 760;
    int windowHeightDip = 560;
    /// 固定位置 ("fixed") 专属锚点（仅在显式设置/捕获固定位置时修改，临时拖动绝不覆写，#453）
    bool hasFixedAnchor = false;
    int fixedX = 0;
    int fixedY = 0;
    double fixedRelX = 0.5;
    double fixedRelY = 0.38;
    std::string fixedMonitorDevice;
    /// 记住上次 ("remember_last") 专属记忆锚点（与 fixed 物理隔离，互不污染，#453）
    bool hasLastAnchor = false;
    int lastX = 0;
    int lastY = 0;
    double lastRelX = 0.5;
    double lastRelY = 0.38;
    std::string lastMonitorDevice;
    bool lockWindowBounds = false;
    std::string excludedApps =
        "KeePass.exe,KeePassXC.exe,1Password.exe,Bitwarden.exe,Enpass.exe,LastPass.exe,RoboForm.exe";
    /// 粘贴队列（Paste Queue）配置：默认通过独立热键触发，绝不侵入日常 Ctrl+C / Ctrl+V
    std::string pasteQueuePasteHotkey = "Alt+Q";
    std::string pasteQueueRecordHotkey = "Alt+Shift+Q";
    std::string pasteQueueAutoFillHotkey;
    bool pasteQueueHijackCtrlV = false;
    bool pasteQueueShowOverlay = true;
    int pasteQueueTabDelayMs = 65;
};

class ClipboardManager final {
public:
    static ClipboardManager& instance();

    /// 主进程启动初始化（在 UI 线程调用，创建 HWND_MESSAGE 监听窗口并打开 Rust 存储）
    /// @param deferDiskLoad true=主线程 0 磁盘读盘，交由后台工作线程以低 I/O 优先级顺序预读并加载 history.t3k（未启用时 0 触盘）
    bool initialize(HINSTANCE hInstance, const std::filesystem::path& customDataDir = {}, bool deferDiskLoad = false);

    /// 持久化存储内核是否已完成磁盘加载（deferDiskLoad=true 模式下用于非阻塞 UI 展示加载态）
    bool isStoreReady() const noexcept { return m_storeReady.load(std::memory_order_acquire); }

    /// 触发延迟持久化存储的后台加载（幂等、线程安全、0 阻塞）
    void triggerDeferredStoreLoad() const;

    /// 等待延迟持久化存储加载完成（仅用于极低频显式写入兜底与单元测试；高频 UI 查询严禁调用）
    bool waitForStoreReady(uint32_t timeoutMs = 3000u) const;

    /// 供悬浮面板在 show/hide 时同步可见态与递增 showEpoch，避免后台自动 Ctrl+V 线程反过来干扰刚瞬间重开的新弹窗
    void notifyPopupVisibilityHint(bool visible, uint64_t showEpoch) noexcept;
    bool isPopupVisibleHint() const noexcept { return m_popupVisibleHint.load(std::memory_order_acquire); }
    uint64_t currentPopupShowEpochHint() const noexcept { return m_popupShowEpochHint.load(std::memory_order_acquire); }

    /// 优雅退出：注销剪贴板监听、排空后台图片编码线程、安全关闭 Rust 存储
    void shutdown();

    /// 读取与更新配置（支持热启停监听与自动淘汰过期记录）
    ClipboardSettings loadSettings() const;
    ClipboardSettings getSettings() const;
    nlohmann::json getSettingsJson() const;
    bool updateSettings(const ClipboardSettings& next);
    void setEnabled(bool enabled);
    bool isEnabled() const noexcept { return m_enabled.load(std::memory_order_acquire); }

    /// 供 ClipboardWindow / SlintClipboardWindow 与 SettingsPage 调用的高速 Rust 查询/操作接口
    nlohmann::json queryItems(const std::string& query, const std::string& kind,
                              uint32_t limit = 80, uint32_t offset = 0,
                              const std::string& groupId = {},
                              bool excludePinned = false) const;
    /// 零 nlohmann::json 反序列化/重编码直通接口：直接透传 Rust 内核 UTF-8 JSON 给 Slint 原生宿主
    std::string queryItemsRawJson(const std::string& query, const std::string& kind,
                                  uint32_t limit = 5000, uint32_t offset = 0,
                                  const std::string& groupId = {},
                                  bool excludePinned = false) const;
    std::string getItemRawJson(uint64_t id) const;
    std::string listGroupsRawJson() const;
    /// 按需读取已缓存来源应用元数据（无锁外 I/O，不返回重型 Base64 列表）
    bool getCachedSourceAppMetadata(const std::string& processExeName, SourceAppMetadata& outMeta) const;
    /// 增量批量返回指定来源进程列表中已解析（含按需补齐）的元数据映射
    /// @param maxMissingExtractPerCall 本次允许对未缓存 .exe 发起磁盘图标提取的上限（0=不限；HDD 传 8 防磁盘抖动）
    std::unordered_map<std::string, SourceAppMetadata> resolveSourceAppsMetadata(
        const std::vector<std::string>& rawProcessExeNames,
        size_t maxMissingExtractPerCall = 0) const;
    nlohmann::json getItem(uint64_t id) const;
    int togglePin(uint64_t id);
    /// 多条置顶自定义排序接口（实现于 ClipboardPinOrderBridge.cpp）：
    /// action: -1=上移一位, +1=下移一位, -2=移至最顶, +2=移至置顶区底部
    bool movePinnedItem(uint64_t id, int action, const std::vector<uint64_t>& visiblePinnedIds = {});
    bool reorderPinnedItem(uint64_t dragId, uint64_t targetId, bool insertAfter);
    bool deleteItem(uint64_t id);
    uint32_t deleteItems(const std::vector<uint64_t>& ids, bool skipPinned = false);
    bool updateItemText(uint64_t id, const std::string& newTextUtf8);
    bool setItemNote(uint64_t id, const std::string& noteUtf8, bool broadcastSync = true);
    uint32_t setNoteByContentHash(const std::string& contentHash, const std::string& noteUtf8);
    uint32_t clearHistory(bool keepPinned);
    nlohmann::json getStats() const;

    /// 剪贴板回收站（软删除后悔药）查询、还原、彻底删除与撤销批次接口（实现于 ClipboardTrashBridge.cpp）
    nlohmann::json queryTrash(const std::string& query = "", uint32_t offset = 0, uint32_t limit = 100) const;
    std::string queryTrashRawJson(const std::string& query = "", uint32_t offset = 0, uint32_t limit = 100) const;
    uint32_t restoreTrashItems(const std::vector<uint64_t>& ids);
    uint32_t restoreAllTrash();
    uint32_t purgeTrashItems(const std::vector<uint64_t>& ids);
    uint32_t emptyTrash();
    std::vector<uint64_t> deleteItemReturningTrashedIds(uint64_t id);
    std::vector<uint64_t> deleteItemsReturningTrashedIds(const std::vector<uint64_t>& ids, bool skipPinned = false);
    std::vector<uint64_t> clearHistoryReturningTrashedIds(bool keepPinned);

    /// 自定义收藏分组管理接口
    nlohmann::json listGroups() const;
    nlohmann::json createGroup(const std::string& nameUtf8);
    bool renameGroup(const std::string& groupId, const std::string& newNameUtf8);
    bool deleteGroup(const std::string& groupId);
    uint32_t setItemsGroup(const std::vector<uint64_t>& ids, const std::string& groupId);

    /// 将历史条目写回系统剪贴板，并可选向 targetHwnd 无感发送 Ctrl+V 粘贴（非纯文本模式原样保留 HTML/RTF 富文本）
    /// @param recoveredFromFocusLoss true 表示本剪贴板窗口刚持有前台焦点并切回目标，需为浏览器/Electron 等多进程应用留出回稳缓冲
    bool activateItem(uint64_t id, bool plainTextOnly, bool autoPaste,
                      HWND targetHwnd = nullptr, bool recoveredFromFocusLoss = false);

    /// 按选定顺序合并多条文本记录写回系统剪贴板并可选无感贴出
    bool activateItemsBatch(const std::vector<uint64_t>& ids, const std::string& separator,
                            bool autoPaste, HWND targetHwnd = nullptr,
                            bool recoveredFromFocusLoss = false);

    // ── 粘贴队列（顺序接力粘贴 / Paste Queue）统一引擎接口 ──
    static constexpr ULONG_PTR kInternalKeyboardInjectedTag = 0x54334B42u; ///< "T3KB" 通用内部合成按键防自回环签名
    static constexpr ULONG_PTR kPasteQueueInjectedTag = 0x54335051u;       ///< "T3PQ" 防底层钩子自触发递归

    nlohmann::json getPasteQueueStateJson() const;
    PasteQueueSnapshot getPasteQueueSnapshot() const;
    size_t enqueueClipboardIds(const std::vector<uint64_t>& ids, bool append = false);
    size_t enqueueSplitLines(const std::string& rawTextUtf8, bool append = false);
    bool togglePasteQueueRecording();
    void stopPasteQueueRecording();
    bool pasteNextFromQueue(HWND targetHwnd = nullptr, bool overridePlainText = false, bool usePlainTextOverride = false);
    bool skipNextInQueue();
    bool stepBackInQueue();
    bool jumpToInQueue(size_t index);
    bool removeFromQueue(uint64_t queueItemId);
    bool moveItemInQueue(size_t fromIndex, size_t toIndex);
    void setPasteQueueLoopMode(bool loop);
    bool startPasteQueueAutoFillTab(HWND targetHwnd = nullptr);
    void stopPasteQueueAutoFill();
    void clearPasteQueue();
    void setPasteQueueObserver(std::function<void(const PasteQueueSnapshot&)> observer);

    /// 供全局唯一 WH_KEYBOARD_LL 调用的 1ns 原子快路径拦截（仅在 Auto-Tab 急停或开启接管 Ctrl+V 时生效）
    bool handlePasteQueueLowLevelKey(const KBDLLHOOKSTRUCT& data, WPARAM wParam) noexcept;

    /// 返回图片历史条目的绝对文件路径（供一键贴图 / 离线 OCR / 原位翻译直连）
    std::filesystem::path resolveImageBlobPath(uint64_t id) const;
    std::filesystem::path getDataDir() const;
    std::filesystem::path getBlobsDir() const;

    /// 核对系统剪贴板序列号，若存在尚未捕获的新内容立即触发一次补采（微秒级无变更短路）
    void syncSystemClipboardIfNeeded();

    /// 注册内容变更通知回调（用于向独立悬浮面板推送实时更新，避免反向依赖 UI 层）
    void setChangeNotifier(std::function<void(const std::string&)> cb);

    /// 注册同进程目标窗口焦点恢复回调（避免反向依赖 UI 层）
    void setTargetFocusRestorer(std::function<void(HWND)> cb);

    /// 按统一 BackupScope 导出剪贴板快照 JSON（由 ConfigBackupService 通过 DIP 回调调用）
    bool exportClipboardBackupJson(
        const tools3000::core::backup::BackupScope& scope,
        nlohmann::json& outJson,
        std::string& outError) const;

    /// 按统一 BackupScope 过滤并幂等去重合并导入剪贴板快照 JSON
    bool importClipboardBackupJson(
        const tools3000::core::backup::BackupScope& scope,
        const nlohmann::json& payloadJson,
        int& outImportedCount,
        std::string& outError);

    /// 登记来源应用的可执行文件路径并提取/缓存其友好名称与彩色原生图标（线程安全，供后台采集与测试调用）
    bool recordSourceAppMetadataForPath(const std::string& processExeName, const std::wstring& exePath);

    /// 活跃内联编辑控件上下文（用于桌面/资源管理器/第三方管理器 F2 重命名零失焦粘贴与拖放识别）
    struct ActiveInlineEditInfo {
        HWND editHwnd = nullptr;
        RECT screenRect{};
        bool hasCaret = false;
        bool isNativeNonOleEdit = false; ///< 标准 Win32 Edit / TEdit 等原生不支持 OLE 文本拖入的编辑框
    };

    /// 登记当前活跃剪贴板悬浮面板顶层句柄（防止误贴入自身或误拦截搜索框按键）
    static void setActiveClipboardPopupHwnd(HWND hwnd) noexcept;
    static HWND activeClipboardPopupHwnd() noexcept;
    static bool isClipboardPopupHwnd(HWND hwnd) noexcept;

    // ── 纯静态隐私策略、来源应用名称归一化与窗口目标校验工具函数（支持离线单元测试） ──
    /// 归一化剪贴板卡片悬停预览策略: "off" | "single_only" | "always"
    static std::string normalizeHoverPreviewMode(std::string_view raw) {
        if (raw == "off" || raw == "always" || raw == "single_only") {
            return std::string(raw);
        }
        return "single_only";
    }

    /// 归一化剪贴板窗口定位模式: "follow_mouse" | "center" | "remember_last" | "fixed"
    static inline std::string normalizeWindowPositionMode(std::string_view raw) {
        if (raw == "follow_mouse" || raw == "center" || raw == "remember_last" || raw == "fixed") {
            return std::string(raw);
        }
        return "follow_mouse";
    }

    static inline std::string normalizeListDensity(std::string_view raw) {
        size_t s = 0;
        while (s < raw.size() && std::isspace(static_cast<unsigned char>(raw[s]))) ++s;
        size_t e = raw.size();
        while (e > s && std::isspace(static_cast<unsigned char>(raw[e - 1]))) --e;
        std::string lower(raw.substr(s, e - s));
        std::transform(lower.begin(), lower.end(), lower.begin(),
                       [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        if (lower == "standard" || lower == "compact") return lower;
        return "comfortable";
    }

    /// 规范化按分类独立记忆列表密度的白名单分类键（仅接受 all/pinned/text/image/files/color，非法返回空串）
    static inline std::string normalizeDensityCategory(std::string_view raw) {
        size_t s = 0;
        while (s < raw.size() && std::isspace(static_cast<unsigned char>(raw[s]))) ++s;
        size_t e = raw.size();
        while (e > s && std::isspace(static_cast<unsigned char>(raw[e - 1]))) --e;
        std::string lower(raw.substr(s, e - s));
        std::transform(lower.begin(), lower.end(), lower.begin(),
                       [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        if (lower == "all" || lower == "pinned" || lower == "text" ||
            lower == "image" || lower == "files" || lower == "color") {
            return lower;
        }
        return {};
    }

    static inline std::unordered_map<std::string, std::string> normalizeListDensityByCategory(
        const std::unordered_map<std::string, std::string>& raw) {
        std::unordered_map<std::string, std::string> out;
        for (const auto& [k, v] : raw) {
            const std::string canonKey = normalizeDensityCategory(k);
            if (!canonKey.empty()) out[canonKey] = normalizeListDensity(v);
        }
        return out;
    }

    static inline std::unordered_map<std::string, std::string> parseListDensityByCategoryJson(
        const nlohmann::json& j) {
        std::unordered_map<std::string, std::string> out;
        if (!j.is_object()) return out;
        for (auto it = j.begin(); it != j.end(); ++it) {
            if (!it.value().is_string()) continue;
            const std::string canonKey = normalizeDensityCategory(it.key());
            if (!canonKey.empty()) out[canonKey] = normalizeListDensity(it.value().get<std::string>());
        }
        return out;
    }

    static inline nlohmann::json listDensityByCategoryToJson(
        const std::unordered_map<std::string, std::string>& map) {
        static constexpr std::array<const char*, 6> kOrderedCategories = {
            "all", "pinned", "text", "image", "files", "color"
        };
        const auto normalized = normalizeListDensityByCategory(map);
        nlohmann::json obj = nlohmann::json::object();
        for (const char* cat : kOrderedCategories) {
            if (const auto it = normalized.find(cat); it != normalized.end()) obj[cat] = it->second;
        }
        return obj;
    }

    /// 按当前配置与目标分类解析生效列表密度（关闭按分类记忆时恒返回全局 listDensity）
    static inline std::string resolveEffectiveListDensity(
        const ClipboardSettings& settings,
        std::string_view category) {
        const std::string fallback = normalizeListDensity(settings.listDensity);
        if (!settings.rememberDensityPerCategory) return fallback;
        const std::string canonKey = normalizeDensityCategory(category);
        if (canonKey.empty()) return fallback;
        if (const auto it = settings.listDensityByCategory.find(canonKey);
            it != settings.listDensityByCategory.end()) {
            return normalizeListDensity(it->second);
        }
        for (const auto& [k, v] : settings.listDensityByCategory) {
            if (normalizeDensityCategory(k) == canonKey) return normalizeListDensity(v);
        }
        return fallback;
    }

    static inline nlohmann::json settingsToJson(const ClipboardSettings& s) {
        return {
            {"enabled", s.enabled},
            {"hotkey", s.hotkey},
            {"maxItems", s.maxItems},
            {"maxDays", s.maxDays},
            {"trashRetentionDays", s.trashRetentionDays},
            {"maxImageMb", s.maxImageMb},
            {"autoPaste", s.autoPaste},
            {"plainTextByDefault", s.plainTextByDefault},
            {"captureImages", s.captureImages},
            {"captureFiles", s.captureFiles},
            {"hidePinnedInOtherCategories", s.hidePinnedInOtherCategories},
            {"hideOnBlur", s.hideOnBlur},
            {"hideOnPaste", s.hideOnPaste},
            {"hideOnPin", s.hideOnPin},
            {"dedupEnabled", s.dedupEnabled},
            {"promoteOnPaste", s.promoteOnPaste},
            {"keepOpenAfterDrag", s.keepOpenAfterDrag},
            {"singleClickPaste", s.singleClickPaste},
            {"autoFocusSearchOnShow", s.autoFocusSearchOnShow},
            {"listDensity", normalizeListDensity(s.listDensity)},
            {"rememberDensityPerCategory", s.rememberDensityPerCategory},
            {"densityScopeHintDismissed", s.densityScopeHintDismissed || s.rememberDensityPerCategory},
            {"listDensityByCategory", listDensityByCategoryToJson(s.listDensityByCategory)},
            {"showPreviewPane", s.showPreviewPane},
            {"minimalMode", s.minimalMode},
            {"hoverPreviewMode", normalizeHoverPreviewMode(s.hoverPreviewMode)},
            {"windowPositionMode", normalizeWindowPositionMode(s.windowPositionMode)},
            {"windowWidthDip", s.windowWidthDip},
            {"singlePaneWidthDip", s.singlePaneWidthDip},
            {"splitPaneWidthDip", s.splitPaneWidthDip},
            {"windowHeightDip", s.windowHeightDip},
            {"hasFixedAnchor", s.hasFixedAnchor},
            {"fixedX", s.fixedX},
            {"fixedY", s.fixedY},
            {"fixedMonitorDevice", s.fixedMonitorDevice},
            {"hasLastAnchor", s.hasLastAnchor},
            {"lastX", s.lastX},
            {"lastY", s.lastY},
            {"lastMonitorDevice", s.lastMonitorDevice},
            {"lockWindowBounds", s.lockWindowBounds},
            {"excludedApps", s.excludedApps},
            {"pasteQueuePasteHotkey", s.pasteQueuePasteHotkey},
            {"pasteQueueRecordHotkey", s.pasteQueueRecordHotkey},
            {"pasteQueueAutoFillHotkey", s.pasteQueueAutoFillHotkey},
            {"pasteQueueHijackCtrlV", s.pasteQueueHijackCtrlV},
            {"pasteQueueShowOverlay", s.pasteQueueShowOverlay},
            {"pasteQueueTabDelayMs", s.pasteQueueTabDelayMs}
        };
    }

    /// 应用密度相关设置补丁（支持 listDensity / rememberDensityPerCategory / listDensityByCategory / resetListDensityByCategory）
    static inline bool applyDensitySettingsPatch(
        ClipboardSettings& settings,
        const nlohmann::json& params) {
        if (!params.is_object()) return false;
        bool touched = false;
        if (params.contains("listDensity") && params["listDensity"].is_string()) {
            settings.listDensity = normalizeListDensity(params["listDensity"].get<std::string>());
            touched = true;
        }
        if (params.contains("rememberDensityPerCategory") && params["rememberDensityPerCategory"].is_boolean()) {
            settings.rememberDensityPerCategory = params["rememberDensityPerCategory"].get<bool>();
            if (settings.rememberDensityPerCategory) settings.densityScopeHintDismissed = true;
            touched = true;
        }
        if (params.contains("densityScopeHintDismissed") && params["densityScopeHintDismissed"].is_boolean()) {
            settings.densityScopeHintDismissed =
                params["densityScopeHintDismissed"].get<bool>() || settings.rememberDensityPerCategory;
            touched = true;
        }
        if (params.contains("resetListDensityByCategory") &&
            params["resetListDensityByCategory"].is_boolean() &&
            params["resetListDensityByCategory"].get<bool>()) {
            settings.listDensityByCategory.clear();
            touched = true;
        } else if (params.contains("listDensityByCategory") && params["listDensityByCategory"].is_object()) {
            settings.listDensityByCategory = parseListDensityByCategoryJson(params["listDensityByCategory"]);
            touched = true;
        }
        return touched;
    }
    static bool isExcludedProcessName(std::string_view processExeName, std::string_view excludedAppsCsv);
    static std::string normalizeProcessKey(std::string_view processExeName);
    static std::string normalizeFriendlyAppName(
        std::string_view fileDescription,
        std::string_view productName,
        std::string_view processExeName);
    static std::string fnv1a128Hex(const uint8_t* data, size_t len);
    static bool isTransientInternalOverlayClass(std::wstring_view className) noexcept;
    static bool isDesktopShellClass(std::wstring_view className) noexcept;
    static bool isInlineEditControlClass(std::wstring_view className) noexcept;
    static bool isNativeNonOleEditClass(std::wstring_view className) noexcept;
    static bool isPointNearInlineEditRect(POINT pt, const RECT& editRect, int padPx) noexcept;
    static bool isSingleLineInlineEditRect(const RECT& editRect, float dpiScale) noexcept;
    static bool shouldPreserveFocusedInlineEditOnDrop(
        bool targetAlreadyForeground,
        bool hasFocusedInlineEdit,
        const RECT& editScreenRect,
        POINT dropScreenPt,
        float dpiScale,
        bool requireSingleLineHeight = false) noexcept;
    static bool queryActiveInlineEditInWindow(HWND rootHwnd, ActiveInlineEditInfo& outInfo) noexcept;
    static HWND normalizeValidTargetHwnd(HWND candidate, HWND selfHwnd) noexcept;
    static HWND findFallbackTargetWindowBelow(HWND selfHwnd) noexcept;
    static bool isTargetForegroundActive(HWND targetHwnd) noexcept;

    /// Issue #153：根据目标进程家族与是否同进程分流失焦切回后的焦点回稳缓冲毫秒数
    static DWORD resolvePostFocusSettleDelayMs(std::string_view targetExe, bool sameProcess) noexcept;

    /// Issue #153：构造软释放残留修饰键 + Ctrl+V 的 SendInput 键序；
    /// 软释放 VK_MENU 前强制前置 0xFC (VK_NONAME) Down+Up 中和脉冲，杜绝激活 Chrome/Edge 菜单栏并吞掉 Ctrl+V
    static std::vector<INPUT> buildCtrlVPasteInputs(
        bool releaseAlt,
        bool releaseShift,
        bool releaseLWin,
        bool releaseRWin);

    /// Discussion #226：生成批量粘贴 promoteOnPaste 置顶时的逆序 touch 列表，使浮顶后严格保持原相对顺序
    static std::vector<uint64_t> buildBatchPromoteTouchOrder(const std::vector<uint64_t>& includedIds);

    /// 剪贴板监听采集决策（单一事实源：在不触发源进程延迟渲染副作用的前提下精准分流）
    enum class ClipboardCaptureDecision {
        CaptureImage,        ///< 采集图片（PNG / CF_DIB / CF_DIBV5）
        CaptureFiles,        ///< 采集文件列表（CF_HDROP）
        CaptureRichText,     ///< 采集纯文本并附带完整校验通过的 CF_HTML / CF_RTF 富文本
        CapturePlainTextOnly ///< 仅采集轻量 CF_UNICODETEXT（严禁触发电子表格的延迟位图/HTML/RTF 渲染）
    };

    /// 电子表格格式特征标识（由枚举的剪贴板格式 ID / 注册名纯判定，0 次 GetClipboardData 调用）
    struct ClipboardFormatSummary {
        bool hasUnicodeText = false;
        bool hasPlainText = false;
        bool hasFiles = false;
        bool hasPng = false;
        bool hasDib = false;
        bool hasPinMeta = false;
        bool hasSpreadsheetFormat = false;
    };

    /// 判断进程名是否为已知电子表格独立进程（et.exe / excel.exe / scalc.exe）
    static bool isSpreadsheetProcessName(std::string_view processExeName) noexcept;

    /// 判断自定义剪贴板格式名称是否属于电子表格/单元格数据特征（如 Biff8/Biff12/XML Spreadsheet/Csv/WPS ET）
    static bool isSpreadsheetFormatName(std::wstring_view formatName) noexcept;

    /// 根据系统剪贴板格式枚举顺序与来源进程决定零侵入采集策略（避免对 WPS/Excel 单元格强拉延迟渲染位图或 HTML）
    static ClipboardCaptureDecision decideClipboardCapturePolicy(
        const std::vector<UINT>& formatOrder,
        const ClipboardFormatSummary& summary,
        std::string_view sourceProcessExeName,
        bool captureImages,
        bool captureFiles) noexcept;

    /// 校验 Windows CF_HTML（HTML Format）字节流头偏移与片段起始标签完整性，拦截残缺/错位 HTML 污染
    static bool isValidCfHtmlPayload(std::string_view rawBytes) noexcept;

    /// 根据系统剪贴板格式枚举顺序判断是否应优先按文本采集，避免对 Excel/Office/网页选字强拉 Delayed Rendering DIB
    static bool shouldPreferTextOverDelayedDib(
        const std::vector<UINT>& formatOrder,
        UINT fmtPng,
        UINT fmtPinMeta) noexcept;

    /// 将原始 PNG 字节极速解码为 24bpp 白底 bottom-up CF_DIB：
    /// 不透明源格式（24bppBGR/24bppRGB/32bppBGR/8bppGray 等）走 WIC 24bppBGR + 逐行 memcpy 零分支快路径，
    /// 透明源格式走白底合成，彻底消除 4K 贴图卡顿与黑边。
    static bool decodePngBytesTo24bppDib(
        const std::vector<uint8_t>& rawPng,
        std::vector<uint8_t>& outDib);

    /// 进程内协同静默旁路：供文本扩展器在「临时写入短语 -> 粘贴 -> 原汁原味还原剪贴板快照」
    /// 期间静默忽略内部剪贴板变更，既绝不给普通用户剪贴板污染隐私标记，又绝不产生重复历史/队列条目。
    void beginInternalClipboardBypass() noexcept;
    void endInternalClipboardBypass(DWORD finalSeqToSuppress = 0) noexcept;

private:
    ClipboardManager() = default;
    ~ClipboardManager();
    ClipboardManager(const ClipboardManager&) = delete;
    ClipboardManager& operator=(const ClipboardManager&) = delete;

    struct PendingCaptureTask {
        uint8_t kind = 0; // 0=Text, 1=Image, 2=Files
        bool deferredExternalImageRead = false;
        DWORD expectedSeq = 0;
        size_t maxImageBytes = 0;
        std::string textUtf8;
        std::vector<uint8_t> rawHtmlBytes;
        std::vector<uint8_t> rawRtfBytes;
        std::vector<uint8_t> rawPngBytes;
        std::vector<uint8_t> rawDibBytes;
        std::string sourceApp;
        std::wstring sourceExePath;
        std::string sourceGroupKey;
        bool replaceSameGroup = false;
    };

    struct PendingDeletedImagesSnapshot {
        std::vector<std::filesystem::path> imagePaths;
        std::vector<std::vector<uint8_t>> preloadedPngBytes;
        bool empty() const noexcept { return imagePaths.empty() && preloadedPngBytes.empty(); }
    };

    PendingDeletedImagesSnapshot capturePendingDeletedImagesForIds(
        const std::vector<uint64_t>& ids,
        bool skipPinned,
        bool fromTrash) const;
    PendingDeletedImagesSnapshot capturePendingDeletedImagesForClear(bool keepPinned) const;
    void publishDeletedImagesEvent(PendingDeletedImagesSnapshot&& snap) const;

    static LRESULT CALLBACK listenerWndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp);
    void ensureListenerRegistered(bool shouldListen);
    void registerNoteSyncListener();
    void syncTrashSettingsOnLoad(ClipboardSettings& loaded) const;
    void applyTrashPolicyFromSettings(int retentionDays) const;
    bool loadStoreOnCurrentThread(bool useBackgroundIo);
    void handleClipboardUpdateDebounced();
    void enqueueTask(PendingCaptureTask&& task);
    void workerLoop(std::stop_token st);
    void processTask(PendingCaptureTask& task, std::stop_token st);
    bool fetchDeferredExternalImage(PendingCaptureTask& task, std::stop_token st);

    bool writeTextToSystemClipboard(
        const std::wstring& wtext,
        const std::vector<uint8_t>& htmlBytes = {},
        const std::vector<uint8_t>& rtfBytes = {});
    bool writeFilesToSystemClipboard(const std::vector<std::wstring>& files);
    bool writePngImageToSystemClipboard(const std::filesystem::path& pngPath);
    std::filesystem::path resolveSafeBlobFile(const std::string& relName) const;
    void sendCtrlVPasteAsync(HWND targetHwnd, bool recoveredFromFocusLoss = false);
    bool writeQueueItemToSystemClipboard(const PasteQueueItem& item, bool plainTextOnly);
    bool sendSynthesizedComboToTarget(HWND targetHwnd, WORD keyVk, bool withCtrl, bool suppressAltMenu);
    void ensureQueueDeliveryWorkerLocked();
    void queueDeliveryLoop(std::stop_token st);
    void handlePasteQueueSnapshotChanged(const PasteQueueSnapshot& snap);

    struct QueueDeliveryTask {
        enum class Kind { SinglePaste, AutoFillTab };
        Kind kind = Kind::SinglePaste;
        PasteQueueItem item;
        bool plainTextOnly = false;
        HWND targetHwnd = nullptr;
        uint64_t generation = 0;
        int tabDelayMs = 65;
    };

    static constexpr UINT_PTR IDT_CLIP_DEBOUNCE = 4101;
    static constexpr UINT kDebounceMs = 85;
    static constexpr size_t kMaxRichTextBytes = 512u * 1024u; // 单条富文本 HTML/RTF 上限 512 KB

    mutable std::mutex m_settingsMutex;
    ClipboardSettings m_settings;
    std::filesystem::path m_dataDir;
    std::filesystem::path m_blobsDir;

    HWND m_listenerHwnd = nullptr;
    bool m_listenerRegistered = false;
    std::atomic<bool> m_initialized{false};
    std::atomic<bool> m_enabled{false};
    std::atomic<bool> m_popupVisibleHint{false};
    std::atomic<uint64_t> m_popupShowEpochHint{0};
    mutable std::atomic<bool> m_storeLoadRequested{false};
    std::atomic<bool> m_storeReady{false};
    std::atomic<bool> m_storeInitOk{false};
    mutable std::mutex m_storeReadyMutex;
    mutable std::condition_variable m_storeReadyCv;
    std::atomic<int> m_internalBypassDepth{0};
    std::atomic<DWORD> m_suppressedSeq{0};
    std::atomic<DWORD> m_lastBypassedSeq{0};
    uint64_t m_internalImageSubId = 0;
    DWORD m_lastProcessedSeq = 0;
    int m_openRetryCount = 0;
    static constexpr int kMaxOpenRetries = 5;

    // 注册 Windows 官方隐私、富文本、图片与电子表格特征剪贴板格式 ID
    UINT m_fmtExcludeMonitor = 0;
    UINT m_fmtCanIncludeHistory = 0;
    UINT m_fmtViewerIgnore = 0;
    UINT m_fmtTextExpanderNonce = 0;
    UINT m_fmtPinMeta = 0;
    UINT m_fmtPng = 0;
    UINT m_fmtHtml = 0;
    UINT m_fmtRtf = 0;
    UINT m_fmtXmlSpreadsheet = 0;
    UINT m_fmtBiff12 = 0;
    UINT m_fmtBiff8 = 0;
    UINT m_fmtBiff5 = 0;
    UINT m_fmtCsv = 0;

    mutable std::mutex m_queueMutex;
    mutable std::condition_variable_any m_queueCv;
    std::deque<PendingCaptureTask> m_queue;
    std::jthread m_worker;

    // 粘贴队列状态机与按需懒启动的串行投递线程（严防连按覆盖剪贴板竞态）
    PasteQueueEngine m_pasteQueue;
    std::atomic<bool> m_pasteQueueHijackCtrlVFast{false};
    std::atomic<bool> m_hijackedCtrlVDown{false};
    std::atomic<bool> m_hijackedEscDown{false};
    std::atomic<uint64_t> m_autoFillGeneration{0};
    std::mutex m_queueDeliveryMutex;
    std::condition_variable_any m_queueDeliveryCv;
    std::deque<QueueDeliveryTask> m_queueDeliveryTasks;
    std::jthread m_queueDeliveryWorker;
    mutable std::mutex m_pasteQueueObserverMutex;
    std::function<void(const PasteQueueSnapshot&)> m_pasteQueueObserver;

    mutable std::mutex m_notifierMutex;
    std::function<void(const std::string&)> m_changeNotifier;
    std::function<void(HWND)> m_targetFocusRestorer;
    void notifyChanged(const nlohmann::json& payload);

    void loadAppMetadataCacheLocked();
    void persistAppMetadataCacheLocked() const;
    nlohmann::json buildAppMetadataForItems(const nlohmann::json& items) const;

    static constexpr size_t kMaxCachedSourceApps = 256;
    mutable std::mutex m_appMetaMutex;
    mutable std::unordered_map<std::string, SourceAppMetadata> m_appMetaCache;
    mutable std::unordered_set<std::string> m_unresolvedAppKeys;
};

}  // namespace tools3000::clipboard

#endif  // TOOLS3000_CLIPBOARD_CLIPBOARDMANAGER_H
