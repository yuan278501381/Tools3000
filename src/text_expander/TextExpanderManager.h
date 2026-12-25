#pragma once
// -----------------------------------------------------------------------------
// TextExpanderManager.h -- 系统级文本扩展器引擎管理器
//
// 核心架构特性:
//   1. Opt-in 零常驻设计：默认关闭，关闭状态下不挂载任何系统钩子、不创建任何线程。
//   2. 独立轻量钩子线程 + 独立展开投递工作线程，WH_KEYBOARD_LL 回调零阻塞、零重资源分配。
//   3. 严格忽略 LLKHF_INJECTED 注入事件，彻底杜绝自触发递归循环。
//   4. 无痕剪贴板粘贴法采用真实 HWND_MESSAGE 所有权 + WM_RENDERFORMAT 延迟渲染消费回执
//      与全部三项 Windows 官方隐私排除标记，异步非阻塞等待目标应用消费后无损还原原剪贴板。
//   5. 短小纯单行 ASCII 展开文本走 KEYEVENTF_UNICODE 零剪贴板极速直注路径。
// -----------------------------------------------------------------------------

#ifndef TOOLS3000_TEXT_EXPANDER_MANAGER_H
#define TOOLS3000_TEXT_EXPANDER_MANAGER_H

#include "core/utils/WinUtils.h"
#include "text_expander/TextExpanderClipboardPolicy.h"
#include "text_expander/TextExpanderMatcher.h"
#include "text_expander/TextExpanderTypes.h"

#include <windows.h>

#include <algorithm>
#include <atomic>
#include <cstdint>
#include <cstring>
#include <deque>
#include <filesystem>
#include <functional>
#include <mutex>
#include <string>
#include <string_view>
#include <thread>
#include <vector>

#include <nlohmann/json.hpp>

namespace tools3000::text_expander {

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

namespace detail {

inline constexpr wchar_t kClipOwnerWindowClassName[] = L"Tools3000_TextExpander_ClipOwner";

/// 注册并缓存三项 Windows 官方剪贴板隐私排除格式与本模块 Nonce 指纹格式
struct PrivateClipboardFormats {
    UINT excludeMonitor = 0;
    UINT canIncludeHistory = 0;
    UINT viewerIgnore = 0;
    UINT textExpanderNonce = 0;
    UINT png = 0;
    UINT html = 0;
    UINT rtf = 0;

    static const PrivateClipboardFormats& get() {
        static const PrivateClipboardFormats formats = []() {
            PrivateClipboardFormats f;
            f.excludeMonitor = RegisterClipboardFormatW(L"ExcludeClipboardContentFromMonitorProcessing");
            f.canIncludeHistory = RegisterClipboardFormatW(L"CanIncludeInClipboardHistory");
            f.viewerIgnore = RegisterClipboardFormatW(L"Clipboard Viewer Ignore");
            f.textExpanderNonce = RegisterClipboardFormatW(L"Tools3000_TextExpander_Nonce");
            f.png = RegisterClipboardFormatW(L"PNG");
            f.html = RegisterClipboardFormatW(L"HTML Format");
            f.rtf = RegisterClipboardFormatW(L"Rich Text Format");
            return f;
        }();
        return formats;
    }
};

inline HGLOBAL allocateUnicodeClipboardMemory(std::wstring_view text) noexcept {
    const size_t bytes = (text.size() + 1) * sizeof(wchar_t);
    HGLOBAL hMem = GlobalAlloc(GMEM_MOVEABLE, bytes);
    if (!hMem) return nullptr;
    void* ptr = GlobalLock(hMem);
    if (!ptr) {
        GlobalFree(hMem);
        return nullptr;
    }
    if (!text.empty()) {
        std::memcpy(ptr, text.data(), text.size() * sizeof(wchar_t));
    }
    static_cast<wchar_t*>(ptr)[text.size()] = L'\0';
    GlobalUnlock(hMem);
    return hMem;
}

inline bool setClipboardBytesFormat(UINT format, const void* data, size_t size) noexcept {
    if (format == 0 || !data || size == 0) return false;
    HGLOBAL hMem = GlobalAlloc(GMEM_MOVEABLE, size);
    if (!hMem) return false;
    void* ptr = GlobalLock(hMem);
    if (!ptr) {
        GlobalFree(hMem);
        return false;
    }
    std::memcpy(ptr, data, size);
    GlobalUnlock(hMem);
    if (!SetClipboardData(format, hMem)) {
        GlobalFree(hMem);
        return false;
    }
    return true;
}

inline bool setClipboardDwordFormat(UINT format, DWORD value) noexcept {
    return setClipboardBytesFormat(format, &value, sizeof(DWORD));
}

inline bool clipboardNonceMatchesLocked(UINT nonceFormat, uint64_t expectedNonce) noexcept {
    if (nonceFormat == 0 || expectedNonce == 0 || !IsClipboardFormatAvailable(nonceFormat)) {
        return false;
    }
    HANDLE hData = GetClipboardData(nonceFormat);
    if (!hData) return false;
    if (GlobalSize(hData) < sizeof(uint64_t)) return false;
    const void* ptr = GlobalLock(hData);
    if (!ptr) return false;
    uint64_t currentNonce = 0;
    std::memcpy(&currentNonce, ptr, sizeof(uint64_t));
    GlobalUnlock(hData);
    return currentNonce == expectedNonce;
}

inline bool writeSnapshotContentsLocked(const ClipboardSnapshot& snapshot) noexcept {
    if (snapshot.wasEmpty) return true;
    size_t restoredFormats = 0;
    for (const auto& blob : snapshot.blobs) {
        if (setClipboardBytesFormat(blob.format, blob.bytes.data(), blob.bytes.size())) {
            ++restoredFormats;
        }
    }
    if (restoredFormats == 0 && !snapshot.plainText.empty()) {
        const size_t bytes = (snapshot.plainText.size() + 1) * sizeof(wchar_t);
        if (setClipboardBytesFormat(CF_UNICODETEXT, snapshot.plainText.c_str(), bytes)) {
            ++restoredFormats;
        }
    }
    return restoredFormats > 0;
}

/// 短生命周期 HWND_MESSAGE 剪贴板所有权窗口（供静态无状态写入/还原接口复用，彻底告别 nullptr 所有权）
class TemporaryClipboardOwner final {
public:
    TemporaryClipboardOwner() noexcept
        : m_hwnd(CreateWindowExW(0, L"STATIC", L"Tools3000 TextExpander Clip Owner", 0,
                                 0, 0, 0, 0, HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr)) {}
    ~TemporaryClipboardOwner() noexcept { if (m_hwnd) DestroyWindow(m_hwnd); }
    TemporaryClipboardOwner(const TemporaryClipboardOwner&) = delete;
    TemporaryClipboardOwner& operator=(const TemporaryClipboardOwner&) = delete;
    [[nodiscard]] HWND hwnd() const noexcept { return m_hwnd; }
    [[nodiscard]] explicit operator bool() const noexcept { return m_hwnd != nullptr; }

private:
    HWND m_hwnd = nullptr;
};

struct SelfEmptyClipboardGuard final {
    bool& flag;
    explicit SelfEmptyClipboardGuard(bool& f) noexcept : flag(f) { flag = true; }
    ~SelfEmptyClipboardGuard() noexcept { flag = false; }
};

}  // namespace detail

/// 工作线程专属 HWND_MESSAGE 剪贴板所有权与延迟渲染消费回执宿主（单线程访问，零死锁消息泵）
class DeferredClipboardOwner {
public:
    DeferredClipboardOwner() = default;
    ~DeferredClipboardOwner() { destroy(); }

    DeferredClipboardOwner(const DeferredClipboardOwner&) = delete;
    DeferredClipboardOwner& operator=(const DeferredClipboardOwner&) = delete;

    /// 在当前线程创建 HWND_MESSAGE 隐藏消息窗口（幂等）
    bool create() {
        if (isValid()) return true;
        HINSTANCE hInst = GetModuleHandleW(nullptr);
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.lpfnWndProc = &DeferredClipboardOwner::wndProc;
        wc.hInstance = hInst;
        wc.lpszClassName = detail::kClipOwnerWindowClassName;
        if (RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) {
            return false;
        }
        m_hwnd = CreateWindowExW(
            0, detail::kClipOwnerWindowClassName, L"", 0,
            0, 0, 0, 0, HWND_MESSAGE, nullptr, hInst, this);
        return m_hwnd != nullptr;
    }

    /// 在创建线程安全销毁窗口（销毁前若仍持有未物化延迟格式则自动实体化，避免留空剪贴板）
    void destroy() {
        if (m_hwnd) {
            if (m_hasDeferredPayload) (void)materializeDeferredIfOwned();
            DestroyWindow(m_hwnd);
            m_hwnd = nullptr;
            (void)UnregisterClassW(detail::kClipOwnerWindowClassName, GetModuleHandleW(nullptr));
        }
        clearState();
    }

    [[nodiscard]] HWND hwnd() const noexcept { return m_hwnd; }
    [[nodiscard]] bool isValid() const noexcept { return m_hwnd != nullptr && IsWindow(m_hwnd) != FALSE; }

    /// 立即非阻塞泵出当前线程消息队列中全部待处理 Win32 消息
    void pumpPendingMessagesNow() noexcept {
        MSG msg{};
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE) != FALSE) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    /// 有界等待并持续泵出消息，直至耗时到达 durationMs 或 stopEarly() 返回 true
    void pumpMessagesFor(DWORD durationMs, const std::function<bool()>& stopEarly = nullptr) {
        pumpPendingMessagesNow();
        if (durationMs == 0u || (stopEarly && stopEarly())) return;
        const uint64_t deadline = GetTickCount64() + durationMs;
        while (!(stopEarly && stopEarly())) {
            const uint64_t now = GetTickCount64();
            if (now >= deadline) break;
            (void)MsgWaitForMultipleObjectsEx(
                0, nullptr, static_cast<DWORD>(deadline - now), QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            pumpPendingMessagesNow();
        }
    }

    /// 零死锁打开剪贴板：单次非阻塞尝试进程锁与 OS 锁，重试退避期间持续泵消息响应外部 WM_RENDERFORMAT
    bool openClipboardPumpingMessages(
        tools3000::core::ScopedClipboardSession& session, int maxAttempts, DWORD retryDelayMs) {
        if (!isValid()) return false;
        const int attempts = (std::max)(1, maxAttempts);
        for (int attempt = 0; attempt < attempts; ++attempt) {
            pumpPendingMessagesNow();
            // processLockTimeoutMs=0：非阻塞探测进程内锁，杜绝同进程读线程触发同步 WM_RENDERFORMAT 时的 ABBA 死锁
            if (session.open(m_hwnd, 1, 0, 0)) return true;
            if (attempt + 1 < attempts && retryDelayMs > 0) pumpMessagesFor(retryDelayMs, nullptr);
        }
        return false;
    }

    /// 使用真实 HWND_MESSAGE 所有权写入短语、三项隐私排除标记与唯一 Nonce；
    /// useDelayedRendering=true 时挂出 CF_UNICODETEXT 延迟渲染等待目标应用消费回执；
    /// useDelayedRendering=false 时直接 Eager 实体写入。
    bool writeUnicodeWithNonce(
        std::wstring_view text, uint64_t nonce, bool useDelayedRendering, DWORD* outClipSeq = nullptr) {
        if (outClipSeq) *outClipSeq = 0;
        if (!isValid()) return false;
        {
            tools3000::core::ScopedClipboardSession clipSession;
            if (!openClipboardPumpingMessages(clipSession, 15, 10)) return false;
            detail::SelfEmptyClipboardGuard selfEmptyGuard(m_selfEmptyingClipboard);
            if (EmptyClipboard() == FALSE) return false;

            m_externalOverwriteDetected = false;
            m_consumedAfterPaste = false;
            m_renderedBeforePaste = false;
            m_pasteDispatchedForCurrentPayload = false;
            m_consumedAtTickMs = 0;
            m_renderFormatCount = 0;

            if (useDelayedRendering) {
                m_deferredText.assign(text.data(), text.size());
                m_hasDeferredPayload = true;
                SetLastError(ERROR_SUCCESS);
                (void)SetClipboardData(CF_UNICODETEXT, nullptr);
                if (IsClipboardFormatAvailable(CF_UNICODETEXT) == FALSE) {
                    m_hasDeferredPayload = false;
                    m_deferredText.clear();
                    return false;
                }
            } else {
                m_deferredText.clear();
                m_hasDeferredPayload = false;
                HGLOBAL hMem = detail::allocateUnicodeClipboardMemory(text);
                if (!hMem || !SetClipboardData(CF_UNICODETEXT, hMem)) {
                    if (hMem) GlobalFree(hMem);
                    return false;
                }
            }

            const auto& fmt = detail::PrivateClipboardFormats::get();
            (void)detail::setClipboardDwordFormat(fmt.excludeMonitor, 1u);
            (void)detail::setClipboardDwordFormat(fmt.canIncludeHistory, 0u);
            (void)detail::setClipboardDwordFormat(fmt.viewerIgnore, 0u);
            if (fmt.textExpanderNonce != 0 && nonce != 0) {
                (void)detail::setClipboardBytesFormat(fmt.textExpanderNonce, &nonce, sizeof(nonce));
            }
        }
        if (outClipSeq) *outClipSeq = GetClipboardSequenceNumber();
        return true;
    }

    /// 标记粘贴热键即将发出（锚定消费回执起点，防止粘贴前第三方监控预读干扰判定）
    void markPasteDispatched(uint64_t /*nowMs*/) noexcept { m_pasteDispatchedForCurrentPayload = true; }

    /// 探测当前系统剪贴板是否仍携带指定 Nonce（泵消息打开，杜绝双边活锁）
    bool probeNonceMatches(uint64_t expectedNonce, int maxAttempts = 6, DWORD retryDelayMs = 8) {
        if (expectedNonce == 0 || !isValid()) return false;
        tools3000::core::ScopedClipboardSession clipSession;
        if (!openClipboardPumpingMessages(clipSession, maxAttempts, retryDelayMs)) return false;
        return detail::clipboardNonceMatchesLocked(
            detail::PrivateClipboardFormats::get().textExpanderNonce, expectedNonce);
    }

    /// 仅在系统剪贴板仍携带 expectedNonce 时无损还原 snapshot（泵消息打开并支持新鲜消费回执顺延）
    bool restoreSnapshotIfNonceMatches(
        const ClipboardSnapshot& snapshot,
        uint64_t expectedNonce,
        bool postponeOnFreshConsume,
        DWORD& outRestoredSeq,
        bool* outPostponedForFreshConsume = nullptr,
        bool* outNonceMismatch = nullptr,
        bool* outExternalOverwrite = nullptr) {
        outRestoredSeq = 0;
        if (outPostponedForFreshConsume) *outPostponedForFreshConsume = false;
        if (outNonceMismatch) *outNonceMismatch = false;
        if (outExternalOverwrite) *outExternalOverwrite = false;
        if (!snapshot.captured || !isValid()) return false;

        const bool consumedBeforeOpen = m_consumedAfterPaste;
        bool restored = false;
        {
            tools3000::core::ScopedClipboardSession clipSession;
            if (!openClipboardPumpingMessages(clipSession, 25, 15)) return false;
            if (m_externalOverwriteDetected) {
                if (outExternalOverwrite) *outExternalOverwrite = true;
                return false;
            }
            if (postponeOnFreshConsume && !consumedBeforeOpen && m_consumedAfterPaste) {
                if (outPostponedForFreshConsume) *outPostponedForFreshConsume = true;
                return false;
            }
            const auto& fmt = detail::PrivateClipboardFormats::get();
            if (!detail::clipboardNonceMatchesLocked(fmt.textExpanderNonce, expectedNonce)) {
                if (outNonceMismatch) *outNonceMismatch = true;
                return false;
            }
            detail::SelfEmptyClipboardGuard selfEmptyGuard(m_selfEmptyingClipboard);
            if (EmptyClipboard() == FALSE) return false;
            restored = detail::writeSnapshotContentsLocked(snapshot);
            if (restored) {
                m_deferredText.clear();
                m_hasDeferredPayload = false;
            }
        }
        if (restored) outRestoredSeq = GetClipboardSequenceNumber();
        return restored;
    }

    /// 若当前窗口仍持有剪贴板所有权且存在未物化延迟载荷，则强制实体化写入
    bool materializeDeferredIfOwned() {
        if (!m_hasDeferredPayload || !isValid()) return false;
        if (GetClipboardOwner() != m_hwnd) {
            m_hasDeferredPayload = false;
            m_deferredText.clear();
            return false;
        }
        tools3000::core::ScopedClipboardSession clipSession;
        if (!openClipboardPumpingMessages(clipSession, 5, 5)) return false;
        if (GetClipboardOwner() != m_hwnd) return false;
        const bool ok = materializeLocked();
        if (ok) m_deferredText.clear();
        return ok;
    }

    /// 清除延迟渲染缓存与回执状态（不操作剪贴板）
    void clearState() noexcept {
        m_deferredText.clear();
        m_hasDeferredPayload = false;
        m_pasteDispatchedForCurrentPayload = false;
        m_consumedAfterPaste = false;
        m_renderedBeforePaste = false;
        m_consumedAtTickMs = 0;
        m_renderFormatCount = 0;
        m_selfEmptyingClipboard = false;
        m_externalOverwriteDetected = false;
    }

    [[nodiscard]] bool hasDeferredPayload() const noexcept { return m_hasDeferredPayload; }
    [[nodiscard]] bool isConsumedAfterPaste() const noexcept { return m_consumedAfterPaste; }
    [[nodiscard]] bool wasRenderedBeforePaste() const noexcept { return m_renderedBeforePaste; }
    [[nodiscard]] uint64_t consumedAtTickMs() const noexcept { return m_consumedAtTickMs; }
    [[nodiscard]] uint32_t renderFormatCount() const noexcept { return m_renderFormatCount; }
    [[nodiscard]] bool isExternalOverwriteDetected() const noexcept { return m_externalOverwriteDetected; }

private:
    static LRESULT CALLBACK wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
        DeferredClipboardOwner* self = nullptr;
        if (msg == WM_NCCREATE) {
            const auto* cs = reinterpret_cast<const CREATESTRUCTW*>(lParam);
            self = static_cast<DeferredClipboardOwner*>(cs->lpCreateParams);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
        } else {
            self = reinterpret_cast<DeferredClipboardOwner*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        }
        return self ? self->handleMessage(hwnd, msg, wParam, lParam)
                    : DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    bool materializeLocked() noexcept {
        if (!m_hasDeferredPayload) return false;
        HGLOBAL hMem = detail::allocateUnicodeClipboardMemory(m_deferredText);
        if (!hMem || !SetClipboardData(CF_UNICODETEXT, hMem)) {
            if (hMem) GlobalFree(hMem);
            return false;
        }
        m_hasDeferredPayload = false;
        return true;
    }

    LRESULT handleMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
        if (msg == WM_RENDERFORMAT) {
            // Win32 铁律：WM_RENDERFORMAT 期间剪贴板已由请求方打开，严禁调用 OpenClipboard / CloseClipboard / EmptyClipboard
            if (static_cast<UINT>(wParam) == CF_UNICODETEXT && materializeLocked()) {
                const uint64_t nowMs = GetTickCount64();
                ++m_renderFormatCount;
                if (m_pasteDispatchedForCurrentPayload) {
                    if (!m_consumedAfterPaste) {
                        m_consumedAfterPaste = true;
                        m_consumedAtTickMs = nowMs;
                    }
                } else {
                    m_renderedBeforePaste = true;
                }
            }
            return 0;
        }
        if (msg == WM_RENDERALLFORMATS) {
            if (m_hasDeferredPayload) {
                tools3000::core::ScopedClipboardSession clipSession;
                if (clipSession.open(hwnd, 1, 0, 0) && GetClipboardOwner() == hwnd) {
                    (void)materializeLocked();
                }
            }
            return 0;
        }
        if (msg == WM_DESTROYCLIPBOARD) {
            if (!m_selfEmptyingClipboard) {
                m_externalOverwriteDetected = true;
                m_hasDeferredPayload = false;
                m_deferredText.clear();
            }
            return 0;
        }
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    HWND m_hwnd = nullptr;
    std::wstring m_deferredText;
    bool m_hasDeferredPayload = false;
    bool m_pasteDispatchedForCurrentPayload = false;
    bool m_consumedAfterPaste = false;
    bool m_renderedBeforePaste = false;
    uint64_t m_consumedAtTickMs = 0;
    uint32_t m_renderFormatCount = 0;
    bool m_selfEmptyingClipboard = false;
    bool m_externalOverwriteDetected = false;
};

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

    /// 全格式无损剪贴板快照数据结构别名（保持向后兼容）
    using ClipboardFormatBlob = tools3000::text_expander::ClipboardFormatBlob;
    using ClipboardSnapshot = tools3000::text_expander::ClipboardSnapshot;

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
    void pumpWorkerMessagesFor(DWORD durationMs, const std::function<bool()>& stopEarly = nullptr);
    void ensurePendingClipboardBypassActive() noexcept;
    void releasePendingClipboardBypass(DWORD seqToSuppress) noexcept;
    void cancelPendingRestore(RestoreCancelReason reason);
    void completePendingRestoreSuccess(DWORD restoredSeq, bool onExit);
    void tryExecutePendingRestore();
    void finalizePendingRestoreOnWorkerExit();

    bool isProcessExcluded(const std::string& lowerExeName) const;
    bool evaluateForegroundWindowPolicy(HWND fgHwnd, std::string& outExeLower);
    bool evaluateForegroundWindowExcluded(HWND fgHwnd);
    bool handleLowLevelKeyDown(const KBDLLHOOKSTRUCT& data);
    void handleForegroundChanged();
    void recordRuleHitAndNotify(const std::string& ruleId);
    void pushStateChangedEvents(bool enabled) const;

    static std::string generateRuleId();
    static void sendBackspaces(size_t count);
    static void sendDirectUnicodeExpansion(
        size_t backspaces,
        std::wstring_view text,
        size_t moveLeftSteps,
        const std::function<void(DWORD)>& waitFn = nullptr);
    static void sendPasteShortcutForWindow(
        HWND targetFgHwnd,
        const std::function<void(DWORD)>& waitFn = nullptr,
        const std::function<void()>& onBeforeMainKey = nullptr);
    static void sendLeftArrows(size_t count);
    static void waitModifiersReleased(
        DWORD maxWaitMs,
        const std::function<void(DWORD)>& waitFn = nullptr);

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
    std::string m_lastHwndExeLower;
    ULONGLONG m_lastKeyTickMs = 0;

    // 生命周期与后台线程管理
    mutable std::mutex m_lifecycleMutex;
    uint64_t m_mouseActivitySubId = 0;

    struct PendingClipboardRestore {
        PendingRestoreSchedule schedule;
        ClipboardSnapshot originalSnapshot;
        DWORD expansionClipSeq = 0;
    };

    std::thread m_workerThread;
    std::mutex m_jobMutex;
    HANDLE m_jobWakeEvent = nullptr;
    std::atomic<DWORD> m_workerThreadId{0};
    std::deque<ExpansionJob> m_jobQueue;
    std::atomic<bool> m_workerRunning{false};

    // 仅由展开投递工作线程单线程访问的剪贴板握手与异步还原状态（0 额外锁竞争）
    DeferredClipboardOwner m_clipOwner;
    PendingClipboardRestore m_pendingRestore;
    bool m_pendingBypassActive = false;

    mutable std::mutex m_callbackMutex;
    std::function<void(const std::string&, uint32_t)> m_onRuleExpanded;
};

}  // namespace tools3000::text_expander

#endif  // TOOLS3000_TEXT_EXPANDER_MANAGER_H
