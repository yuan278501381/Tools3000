#pragma once
// -----------------------------------------------------------------------------
// TextExpanderManager.h -- 系统级文本扩展器引擎管理器
//
// 核心架构特性:
//   1. Opt-in 零常驻设计：默认关闭，关闭状态下不挂载任何系统钩子、不创建任何线程。
//   2. 独立轻量钩子线程 + 独立展开投递工作线程，WH_KEYBOARD_LL 回调零阻塞、零重资源分配。
//   3. 严格忽略 LLKHF_INJECTED 注入事件，彻底杜绝自触发递归循环。
//   4. 无痕剪贴板粘贴法附带全部三项 Windows 官方隐私排除标记，100% 不污染
//      Tools3000 剪贴板历史与 Windows Win+V，并在 140ms 后无痕还原原剪贴板。
//   5. 短小纯单行 ASCII 展开文本走 KEYEVENTF_UNICODE 零剪贴板极速直注路径。
// -----------------------------------------------------------------------------

#ifndef TOOLS3000_TEXT_EXPANDER_MANAGER_H
#define TOOLS3000_TEXT_EXPANDER_MANAGER_H

#include "text_expander/TextExpanderMatcher.h"
#include "text_expander/TextExpanderTypes.h"

#include <windows.h>

#include <atomic>
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <filesystem>
#include <functional>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#include <nlohmann/json.hpp>

namespace tools3000::text_expander {

class TextExpanderManager {
public:
    static TextExpanderManager& instance();

    /// 初始化管理器：从 ConfigManager 与规则 JSON 加载状态；仅在 enabled==true 时挂载钩子
    void initialize();

    /// 配置还原/导入/重置后线程安全热重载：重读 /textExpander 配置与磁盘规则文件并按最新启用态同步钩子
    void reloadFromConfigAndDisk();

    /// 安全停机：卸载所有钩子并回收后台线程
    void shutdown();

    /// 总开关控制（开启时即时挂钩，关闭时彻底卸载钩子与工作线程，回归零占用）
    bool setEnabled(bool enabled);
    bool isEnabled() const noexcept;

    /// 读取当前完整设置 JSON（供 IPC textExpander.getSettings）
    nlohmann::json getSettingsJson() const;

    /// 局部或全量更新设置（供 IPC textExpander.updateSettings）
    nlohmann::json updateSettings(const nlohmann::json& params);

    /// 获取全部短语规则 JSON 数组（供 IPC textExpander.listRules）
    nlohmann::json listRulesJson() const;

    /// 新增或更新单条规则（含长度与重复校验，供 IPC textExpander.upsertRule）
    nlohmann::json upsertRule(const nlohmann::json& params);

    /// 删除单条规则（供 IPC textExpander.deleteRule）
    nlohmann::json deleteRule(const std::string& id);

    /// 切换单条规则启用状态（供 IPC textExpander.toggleRule）
    nlohmann::json toggleRule(const std::string& id, bool enabled);

    /// 批量导入规则（支持 merge / replace，供 IPC textExpander.importRules）
    nlohmann::json importRules(const nlohmann::json& params);

    /// 导出规则 JSON 载荷（供 IPC textExpander.exportRules）
    nlohmann::json exportRulesJson() const;

    /// 沙箱试跑单条规则草稿（支持精确/通配符/正则 + 文本/Lua/外部脚本，零真粘贴污染，供 IPC textExpander.testRule）
    nlohmann::json testRuleJson(const nlohmann::json& params) const;

    /// 单条规则求值结果（供异步展开线程、沙箱试跑与单元测试共用）
    struct ScriptExpansionResult {
        bool success = false;
        std::wstring outputW;
        size_t moveLeftSteps = 0;
        std::string error;
        int64_t elapsedMs = 0;
    };

    /// 纯沙箱求值单条规则展开输出（绝不触碰键盘或修改系统剪贴板）
    static ScriptExpansionResult evaluateRuleExpansion(
        const TextExpanderRule& rule,
        const std::wstring& matchedTextW,
        const std::vector<std::wstring>& capturesW,
        std::wstring_view clipboardTextW);

    /// 可选注册规则命中回调（用于宿主额外观测或通知）
    void setOnRuleExpandedCallback(std::function<void(const std::string& ruleId, uint32_t hitCount)> cb);

    /// 前台窗口变更通知（由宿主统一 EVENT_SYSTEM_FOREGROUND 守护调用，免去独立 SetWinEventHook 开销）
    void notifyForegroundChanged();

    /// 测试辅助：指定隔离规则文件路径（严禁在生产路径调用）
    void setRulesFilePathForTesting(const std::filesystem::path& path);

    /// 全格式无损剪贴板快照数据结构（支持纯文本、图片、文件、HTML/RTF 及原始隐私标记无损往返）
    struct ClipboardFormatBlob {
        UINT format = 0;
        std::vector<uint8_t> bytes;
    };

    struct ClipboardSnapshot {
        bool captured = false;
        bool wasEmpty = false;
        bool truncatedBySizeLimit = false;
        std::wstring plainText;
        std::vector<ClipboardFormatBlob> blobs;
    };

    /// 纯算法：判定剪贴板格式是否适合安全深拷贝与无损还原（排除 GDI 句柄与自动合成/临时指纹格式）
    static bool isSafeRestorableClipboardFormat(UINT format, bool hasUnicodeText, UINT nonceFormat) noexcept;

    /// 捕获当前系统剪贴板全格式无损快照（含纯文本、图片 DIB/PNG、文件 HDROP、HTML/RTF 与原始隐私标志）
    static ClipboardSnapshot captureClipboardSnapshot();

    /// 将展开短语写入系统剪贴板并附带官方隐私排除标记与唯一 Nonce 指纹（供粘贴与还原校验）
    static bool writeExpansionToClipboardWithNonce(const std::wstring& text, uint64_t nonce);

    /// 仅在系统剪贴板仍携带本次展开 Nonce 指纹时无损还原原快照；若用户期间执行新 Ctrl+C 则安全放弃
    static bool restoreClipboardSnapshotIfNonceMatches(
        const ClipboardSnapshot& snapshot,
        uint64_t expectedNonce,
        DWORD& outRestoredSeq);

private:
    TextExpanderManager() = default;
    ~TextExpanderManager();

    TextExpanderManager(const TextExpanderManager&) = delete;
    TextExpanderManager& operator=(const TextExpanderManager&) = delete;

    struct ExpansionJob {
        std::string ruleId;
        size_t eraseCount = 0;
        TextExpanderRule rule;
        std::wstring replacementW;
        std::wstring matchedTextW;
        std::vector<std::wstring> capturesW;
        bool restoreClipboard = true;
        bool triggeredByDelimiter = false;
        bool delimiterConsumed = false;
        bool keepDelimiter = true;
        wchar_t delimiterChar = L'\0';
        HWND targetFgHwnd = nullptr;
    };

    void loadSettingsFromConfigLocked();
    void saveSettingsToConfigLocked() const;
    void loadRulesFromDiskLocked();
    bool saveRulesToDiskLocked() const;
    void syncMatcherRulesLocked();

    void startRuntimeWorkers();
    void stopRuntimeWorkers();

    void expansionWorkerLoop();
    void executeExpansionJob(const ExpansionJob& job);

    bool isProcessExcluded(const std::string& lowerExeName) const;
    bool evaluateForegroundWindowExcluded(HWND fgHwnd);
    bool handleLowLevelKeyDown(const KBDLLHOOKSTRUCT& data);
    void handleForegroundChanged();
    void recordRuleHitAndNotify(const std::string& ruleId);
    void pushStateChangedEvents(bool enabled) const;

    static std::string generateRuleId();
    static void sendBackspaces(size_t count);
    static void sendDirectUnicodeExpansion(size_t backspaces, std::wstring_view text, size_t moveLeftSteps);
    static void sendPasteShortcutForWindow(HWND targetFgHwnd);
    static void sendLeftArrows(size_t count);
    static void waitModifiersReleased(DWORD maxWaitMs);

    mutable std::mutex m_stateMutex;
    TextExpanderSettings m_settings;
    std::vector<TextExpanderRule> m_rules;
    std::filesystem::path m_rulesFilePath;
    bool m_initialized = false;

    mutable std::mutex m_matcherMutex;
    TextExpanderMatcher m_matcher;

    std::atomic<bool> m_enabled{false};
    std::atomic<bool> m_expanding{false};
    std::atomic<bool> m_mouseClicked{false};
    std::atomic<bool> m_foregroundDirty{true};
    std::atomic<uint64_t> m_policyEpoch{1};

    // 钩子线程私有状态（由唯一 KeyboardHook 输入线程串行回调，无锁高速路径）
    HWND m_lastCheckedHwnd = nullptr;
    uint64_t m_lastCheckedPolicyEpoch = 0;
    bool m_lastHwndExcluded = false;
    ULONGLONG m_lastKeyTickMs = 0;

    // 生命周期与后台线程管理
    mutable std::mutex m_lifecycleMutex;
    uint64_t m_mouseActivitySubId = 0;

    std::thread m_workerThread;
    std::mutex m_jobMutex;
    std::condition_variable m_jobCv;
    std::deque<ExpansionJob> m_jobQueue;
    std::atomic<bool> m_workerRunning{false};

    mutable std::mutex m_callbackMutex;
    std::function<void(const std::string&, uint32_t)> m_onRuleExpanded;
};

}  // namespace tools3000::text_expander

#endif  // TOOLS3000_TEXT_EXPANDER_MANAGER_H
