// ─────────────────────────────────────────────────────────────────────────────
// ChineseScriptSelectionConverter.cpp — 全局选区「简繁互转」原地替换实现
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/ChineseScriptSelectionConverter.h"

#include "clipboard/ClipboardManager.h"
#include "core/events/EventBus.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/TraceId.h"
#include "core/utils/UiThreadJoin.h"
#include "core/utils/WinUtils.h"
#include "text_expander/TextExpanderManager.h"

#include <filesystem>
#include <optional>
#include <utility>

namespace tools3000::ui {

namespace {

using tools3000::core::text::ChineseConvertDirection;
using tools3000::core::text::ChineseScript;
using tools3000::core::text::ChineseScriptConversion;
using tools3000::core::text::ChineseScriptConverter;
using tools3000::text_expander::TextExpanderManager;

constexpr const char* kDefaultHotkeyDisplay = "Alt+Shift+X";
// 目标应用消费 Ctrl+V 的等待窗口（Electron/Office 偏慢，略长于文本扩展器的 160ms）
constexpr DWORD kPasteConsumeDelayMs = 250;
// 微信等 IM 客户端异步读取剪贴板：250ms 后还原会被它读到原文，保留 1 秒
constexpr DWORD kLateClipboardPasteHoldMs = 1000;
// 浮窗「替换原文」后等待原窗口回到前台的上限
constexpr DWORD kForegroundWaitMs = 600;
constexpr DWORD kModifierReleaseWaitMs = 300;

std::atomic<uint64_t> g_clipboardNonceSeq{0};

/// 高位打标的 Nonce，与文本扩展器自增 Nonce 空间隔离，避免互相误判「剪贴板仍是本次内容」
uint64_t nextClipboardNonce() noexcept {
    return (uint64_t{1} << 62) | (g_clipboardNonceSeq.fetch_add(1, std::memory_order_acq_rel) + 1);
}

/// 进程内剪贴板静默旁路：抓取选区的 Ctrl+C、临时写入与快照还原均不进入剪贴板历史与粘贴队列
class ScopedClipboardHistoryBypass final {
public:
    ScopedClipboardHistoryBypass() noexcept {
        tools3000::clipboard::ClipboardManager::instance().beginInternalClipboardBypass();
    }
    ~ScopedClipboardHistoryBypass() noexcept {
        tools3000::clipboard::ClipboardManager::instance().endInternalClipboardBypass(m_finalSeq);
    }
    ScopedClipboardHistoryBypass(const ScopedClipboardHistoryBypass&) = delete;
    ScopedClipboardHistoryBypass& operator=(const ScopedClipboardHistoryBypass&) = delete;

    void setFinalSequence(DWORD seq) noexcept { m_finalSeq = seq; }

private:
    DWORD m_finalSeq = 0;
};

void publishToast(std::wstring message) {
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{std::move(message)});
}

/// 等待用户松开触发热键的修饰键，避免 Ctrl+V 叠加 Shift/Alt 变成其它快捷键
void waitForModifierKeysReleased(DWORD maxWaitMs) {
    const ULONGLONG deadline = GetTickCount64() + maxWaitMs;
    while (GetTickCount64() < deadline) {
        const bool anyDown =
            ((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) ||
            ((GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0) ||
            ((GetAsyncKeyState(VK_MENU) & 0x8000) != 0) ||
            ((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) ||
            ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0);
        if (!anyDown) {
            return;
        }
        Sleep(10);
    }
}

bool waitForForegroundRoot(HWND root, DWORD timeoutMs) {
    const ULONGLONG deadline = GetTickCount64() + timeoutMs;
    for (;;) {
        HWND fg = GetForegroundWindow();
        if (fg && (fg == root || GetAncestor(fg, GA_ROOT) == root)) {
            return true;
        }
        if (GetTickCount64() >= deadline) {
            return false;
        }
        Sleep(10);
    }
}

/// 目标窗口所属进程的文件名（如 Weixin.exe）；取不到时返回空串
std::wstring processFileNameForWindow(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd)) {
        return {};
    }
    HWND root = GetAncestor(hwnd, GA_ROOT);
    const std::wstring path = tools3000::core::WinUtils::getProcessPathFromWindow(root ? root : hwnd);
    return path.empty() ? std::wstring{} : std::filesystem::path(path).filename().wstring();
}

/// 临时写入 text（附隐私标记与 Nonce）-> 向目标窗口发送粘贴 -> 等待消费 holdMs -> 仅当剪贴板仍是本次内容时还原快照
bool pasteWithSnapshotRestore(
    HWND targetHwnd,
    const std::wstring& text,
    DWORD holdMs,
    const TextExpanderManager::ClipboardSnapshot& restoreTo,
    ScopedClipboardHistoryBypass& bypass) {
    const uint64_t nonce = nextClipboardNonce();
    if (!TextExpanderManager::writeExpansionToClipboardWithNonce(text, nonce)) {
        return false;
    }
    waitForModifierKeysReleased(kModifierReleaseWaitMs);
    Sleep(10);
    TextExpanderManager::sendPasteShortcutForWindow(targetHwnd);
    Sleep(holdMs);
    DWORD restoredSeq = 0;
    if (TextExpanderManager::restoreClipboardSnapshotIfNonceMatches(restoreTo, nonce, restoredSeq)) {
        bypass.setFinalSequence(restoredSeq);
    }
    return true;
}

/// 未发生粘贴时（无变化/失败），把被抓取选区覆盖的剪贴板还原为抓取前快照
void restoreSnapshotWithoutPaste(
    const TextExpanderManager::ClipboardSnapshot& snapshot,
    const std::wstring& placeholder,
    ScopedClipboardHistoryBypass& bypass) {
    if (!snapshot.captured) {
        return;
    }
    const uint64_t nonce = nextClipboardNonce();
    if (!TextExpanderManager::writeExpansionToClipboardWithNonce(placeholder, nonce)) {
        return;
    }
    DWORD restoredSeq = 0;
    if (TextExpanderManager::restoreClipboardSnapshotIfNonceMatches(snapshot, nonce, restoredSeq)) {
        bypass.setFinalSequence(restoredSeq);
    }
}

bool hasNonWhitespace(const std::wstring& text) noexcept {
    return text.find_first_not_of(L" \t\r\n\f\v　") != std::wstring::npos;
}

}  // namespace

ChineseScriptSelectionConverter& ChineseScriptSelectionConverter::instance() {
    static ChineseScriptSelectionConverter inst;
    return inst;
}

ChineseScriptSelectionConverter::~ChineseScriptSelectionConverter() {
    shutdown();
}

ChineseScriptSelectionConverter::Outcome ChineseScriptSelectionConverter::classifyOutcome(
    bool selectionCaptured, const ChineseScriptConversion& conversion) noexcept {
    if (!selectionCaptured) {
        return Outcome::NoSelection;
    }
    if (!conversion.success) {
        return Outcome::Failed;
    }
    if (conversion.changedChars == 0) {
        return Outcome::Unchanged;
    }
    return Outcome::Converted;
}

std::wstring ChineseScriptSelectionConverter::formatOutcomeToast(
    Outcome outcome, ChineseScript targetScript, std::string_view hotkeyDisplay) {
    switch (outcome) {
        case Outcome::NoSelection: {
            const std::string key = hotkeyDisplay.empty() ? std::string(kDefaultHotkeyDisplay) : std::string(hotkeyDisplay);
            const std::wstring keyW = tools3000::core::WinUtils::utf8ToWstring(key);
            return tools3000::core::trFmtW(L"请先选中要转换的文字后再按 {0}", L"Select text first, then press {0}", {keyW});
        }
        case Outcome::Unchanged:
            return tools3000::core::trW(L"未发现需要转换的字符", L"No characters to convert");
        case Outcome::Converted:
            return targetScript == ChineseScript::Traditional
                ? tools3000::core::trW(L"已转换为繁体中文", L"Converted to Traditional Chinese")
                : tools3000::core::trW(L"已转换为简体中文", L"Converted to Simplified Chinese");
        case Outcome::Failed:
        default:
            return tools3000::core::trW(L"简繁转换失败，原文未改动", L"Chinese conversion failed. The original text was not changed.");
    }
}

DWORD ChineseScriptSelectionConverter::pasteHoldMsForProcess(std::wstring_view exeFileName) noexcept {
    return tools3000::core::WinUtils::isLateClipboardProcessName(exeFileName) ? kLateClipboardPasteHoldMs
                                                                             : kPasteConsumeDelayMs;
}

bool ChineseScriptSelectionConverter::selectionStillMatches(std::wstring_view expected, std::wstring_view recaptured) {
    const auto normalize = [](std::wstring_view s) {
        std::wstring out;
        out.reserve(s.size());
        for (size_t i = 0; i < s.size(); ++i) {
            if (s[i] == L'\r') {
                out.push_back(L'\n');
                if (i + 1 < s.size() && s[i + 1] == L'\n') {
                    ++i;
                }
                continue;
            }
            out.push_back(s[i]);
        }
        const size_t last = out.find_last_not_of(L" \t\n\f\v\x3000");
        out.erase(last == std::wstring::npos ? 0 : last + 1);
        return out;
    };
    const std::wstring wanted = normalize(expected);
    return !wanted.empty() && wanted == normalize(recaptured);
}

template <typename Fn>
bool ChineseScriptSelectionConverter::startWorker(Fn&& fn) {
    if (m_shuttingDown.load(std::memory_order_acquire)) {
        return false;
    }
    bool expected = false;
    if (!m_busy.compare_exchange_strong(expected, true, std::memory_order_acq_rel)) {
        LOG_INFO("Chinese script conversion skipped: previous conversion still running");
        return false;
    }
    std::lock_guard lock(m_workerMutex);
    if (m_worker.joinable()) {
        // 上一个任务已清除忙碌标记，仅剩线程收尾，join 近乎即时
        m_worker.join();
    }
    const std::string traceId = tools3000::core::TraceId::current();
    m_worker = std::jthread([this, traceId, task = std::forward<Fn>(fn)]() mutable {
        tools3000::core::TraceId::setCurrent(traceId);
        struct BusyReset {
            std::atomic<bool>& flag;
            ~BusyReset() { flag.store(false, std::memory_order_release); }
        } reset{m_busy};
        task();
    });
    return true;
}

void ChineseScriptSelectionConverter::triggerInPlaceConvert(HWND foregroundHwnd, const std::string& hotkeyDisplay) {
    LOG_INFO("Chinese script in-place conversion triggered: hotkey={}", hotkeyDisplay);
    startWorker([this, foregroundHwnd, hotkeyDisplay]() {
        runInPlaceConvert(foregroundHwnd, hotkeyDisplay);
    });
}

void ChineseScriptSelectionConverter::replaceSelectionInWindowAsync(
    HWND targetHwnd, std::wstring text, std::wstring expectedSelection) {
    if (!startWorker([this, targetHwnd, text, expectedSelection]() {
            runReplaceSelection(targetHwnd, text, expectedSelection);
        })) {
        // 忙碌时退化为复制，保证用户点击后总能拿到结果
        tools3000::core::WinUtils::copyToClipboard(text);
        publishToast(tools3000::core::trW(L"已复制转换结果到剪贴板", L"Converted text copied to clipboard"));
    }
}

void ChineseScriptSelectionConverter::runInPlaceConvert(HWND foregroundHwnd, const std::string& hotkeyDisplay) {
    // 1. 抓取选区前先快照用户剪贴板（全格式），整个流程结束后无损还原
    const TextExpanderManager::ClipboardSnapshot snapshot = TextExpanderManager::captureClipboardSnapshot();
    ScopedClipboardHistoryBypass bypass;

    const DWORD seqBefore = GetClipboardSequenceNumber();
    const std::string selectedUtf8 = tools3000::core::WinUtils::captureSelectedText();
    const bool clipboardTouched = (GetClipboardSequenceNumber() != seqBefore);
    if (m_shuttingDown.load(std::memory_order_acquire)) {
        return;
    }

    // 2. 原样（不裁剪首尾空白、不截断）离线转换，保证替换后排版完全一致
    const std::wstring selected = tools3000::core::WinUtils::utf8ToWstring(selectedUtf8);
    const bool captured = hasNonWhitespace(selected);
    ChineseScriptConversion conversion{};
    if (captured) {
        conversion = ChineseScriptConverter::convert(selected, ChineseConvertDirection::Auto);
    }
    Outcome outcome = classifyOutcome(captured, conversion);

    // 3. 有变化才粘贴替换；否则仅把被 Ctrl+C 覆盖的剪贴板还原
    const std::wstring targetExe = processFileNameForWindow(foregroundHwnd ? foregroundHwnd : GetForegroundWindow());
    const DWORD holdMs = pasteHoldMsForProcess(targetExe);
    if (outcome == Outcome::Converted) {
        if (!pasteWithSnapshotRestore(foregroundHwnd, conversion.text, holdMs, snapshot, bypass)) {
            LOG_WARN("Chinese script in-place conversion: clipboard unavailable, selection left unchanged");
            outcome = Outcome::Failed;
            if (clipboardTouched) {
                restoreSnapshotWithoutPaste(snapshot, selected, bypass);
            }
        }
    } else if (clipboardTouched) {
        restoreSnapshotWithoutPaste(snapshot, selected, bypass);
    }

    LOG_INFO("Chinese script in-place conversion finished: outcome={}, target={}, chars={}, changed={}, app={}, holdMs={}",
             static_cast<int>(outcome),
             ChineseScriptConverter::scriptLanguageCode(conversion.targetScript),
             selected.size(), conversion.changedChars,
             tools3000::core::WinUtils::wstringToUtf8(targetExe), holdMs);
    if (!m_shuttingDown.load(std::memory_order_acquire)) {
        publishToast(formatOutcomeToast(outcome, conversion.targetScript, hotkeyDisplay));
    }
}

void ChineseScriptSelectionConverter::runReplaceSelection(
    HWND targetHwnd, const std::wstring& text, const std::wstring& expectedSelection) {
    HWND root = (targetHwnd && IsWindow(targetHwnd)) ? GetAncestor(targetHwnd, GA_ROOT) : nullptr;
    if (!root) {
        root = targetHwnd;
    }
    const bool backInFront = root && IsWindow(root) && waitForForegroundRoot(root, kForegroundWaitMs);
    if (m_shuttingDown.load(std::memory_order_acquire)) {
        return;
    }
    if (!backInFront) {
        LOG_WARN("Chinese script replace: original window did not return to foreground, copying result instead");
        tools3000::core::WinUtils::copyToClipboard(text);
        publishToast(tools3000::core::trW(L"无法切回原窗口，已将转换结果复制到剪贴板",
            L"Could not return to the original window. Converted text copied to clipboard."));
        return;
    }

    const TextExpanderManager::ClipboardSnapshot snapshot = TextExpanderManager::captureClipboardSnapshot();
    std::optional<ScopedClipboardHistoryBypass> bypass;
    bypass.emplace();
    const std::wstring targetExe = processFileNameForWindow(targetHwnd);

    // 粘贴前确认原选区仍在：微信等输入框在浮窗夺焦后会清除选区，此时粘贴只会插入、原文残留，改为复制结果并提示
    if (!expectedSelection.empty()) {
        const std::wstring recaptured =
            tools3000::core::WinUtils::utf8ToWstring(tools3000::core::WinUtils::captureSelectedText());
        if (m_shuttingDown.load(std::memory_order_acquire)) {
            return;
        }
        if (!selectionStillMatches(expectedSelection, recaptured)) {
            LOG_WARN("Chinese script replace: original selection no longer present (app={}, recapturedChars={}), copying result instead",
                     tools3000::core::WinUtils::wstringToUtf8(targetExe), recaptured.size());
            bypass.reset();
            tools3000::core::WinUtils::copyToClipboard(text);
            publishToast(tools3000::core::trW(L"原选区已不在，未直接替换（避免重复插入）；转换结果已复制，请选中原文后按 Ctrl+V", L"The original selection is gone, so nothing was replaced. The converted text is copied: select the original text and press Ctrl+V."));
            return;
        }
    }

    const DWORD holdMs = pasteHoldMsForProcess(targetExe);
    if (!pasteWithSnapshotRestore(targetHwnd, text, holdMs, snapshot, *bypass)) {
        LOG_WARN("Chinese script replace: clipboard unavailable, original text left unchanged");
        publishToast(tools3000::core::trW(L"简繁转换失败，原文未改动", L"Chinese conversion failed. The original text was not changed."));
        return;
    }
    LOG_INFO("Chinese script replace finished: chars={}, app={}, holdMs={}",
             text.size(), tools3000::core::WinUtils::wstringToUtf8(targetExe), holdMs);
}

void ChineseScriptSelectionConverter::shutdown() {
    m_shuttingDown.store(true, std::memory_order_release);
    std::lock_guard lock(m_workerMutex);
    if (m_worker.joinable()) {
        tools3000::core::joinWorkerWhilePumpingSentMessages(m_worker, 1500);
    }
}

}  // namespace tools3000::ui
