// ─────────────────────────────────────────────────────────────────────────────
// XyplorerIntegrationClient.cpp — XYplorer 文件管理器原生 WM_COPYDATA 集成客户端实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/XyplorerIntegrationClient.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <atomic>
#include <cstdint>
#include <cstring>
#include <cwctype>

namespace tools3000::core {

namespace {

constexpr const wchar_t* kXyplorerReplyWndClass = L"Tools3000_XyplorerCopyDataReplyWnd";

struct XyplorerCopyDataReplyContext {
    std::wstring decodedText;
    bool received = false;
};

bool isAsciiAlphaW(wchar_t ch) noexcept {
    return (ch >= L'A' && ch <= L'Z') || (ch >= L'a' && ch <= L'z');
}

bool equalsInsensitiveW(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (std::towlower(a[i]) != std::towlower(b[i])) {
            return false;
        }
    }
    return true;
}

bool startsWithInsensitiveW(std::wstring_view hay, std::wstring_view prefix) noexcept {
    if (prefix.empty() || hay.size() < prefix.size()) return false;
    for (size_t i = 0; i < prefix.size(); ++i) {
        if (std::towlower(hay[i]) != std::towlower(prefix[i])) {
            return false;
        }
    }
    return true;
}

bool isBidiOrBomOrSpaceW(wchar_t ch) noexcept {
    if (std::iswspace(ch)) return true;
    return ch == 0xFEFF ||
           ch == 0x200E || ch == 0x200F ||
           (ch >= 0x202A && ch <= 0x202E) ||
           (ch >= 0x2066 && ch <= 0x2069);
}

std::wstring trimAndCleanTokenW(std::wstring_view raw) {
    std::wstring out;
    out.reserve(raw.size());
    for (wchar_t ch : raw) {
        // 剥离隐形双向隔离符与 BOM，保留正文空白交由首尾裁剪处理
        if (ch == 0xFEFF ||
            ch == 0x200E || ch == 0x200F ||
            (ch >= 0x202A && ch <= 0x202E) ||
            (ch >= 0x2066 && ch <= 0x2069)) {
            continue;
        }
        out.push_back(ch);
    }
    while (!out.empty() && isBidiOrBomOrSpaceW(out.front())) {
        out.erase(out.begin());
    }
    while (!out.empty() && isBidiOrBomOrSpaceW(out.back())) {
        out.pop_back();
    }
    if (out.size() >= 2 && out.front() == L'"' && out.back() == L'"') {
        out = out.substr(1, out.size() - 2);
        while (!out.empty() && isBidiOrBomOrSpaceW(out.front())) {
            out.erase(out.begin());
        }
        while (!out.empty() && isBidiOrBomOrSpaceW(out.back())) {
            out.pop_back();
        }
    }
    return out;
}

bool hasForbiddenPathCharsW(std::wstring_view sv, size_t startIndex) noexcept {
    for (size_t i = startIndex; i < sv.size(); ++i) {
        const wchar_t ch = sv[i];
        if (ch < 0x20 || ch == L':' || ch == L'*' || ch == L'?' ||
            ch == L'"' || ch == L'<' || ch == L'>' || ch == L'|') {
            return true;
        }
    }
    return false;
}

bool isVirtualOrNonFilesystemPathW(std::wstring_view s) noexcept {
    if (s.empty() || s == L"." || s == L"..") return true;
    // 未展开的 XYplorer 变量占位符（如 "<curitem>" / "<curpath>"）
    if (s.front() == L'<' && s.back() == L'>') return true;
    // Shell 虚拟命名空间 / 协议 URI / XYplorer 虚拟容器（纸质文件夹、目录集、搜索视图等）
    if (s.find(L"://") != std::wstring_view::npos ||
        startsWithInsensitiveW(s, L"::") ||
        startsWithInsensitiveW(s, L"shell:") ||
        startsWithInsensitiveW(s, L"paper:") ||
        startsWithInsensitiveW(s, L"catalog:") ||
        startsWithInsensitiveW(s, L"branch:") ||
        startsWithInsensitiveW(s, L"search:") ||
        startsWithInsensitiveW(s, L"file:") ||
        startsWithInsensitiveW(s, L"ftp:") ||
        startsWithInsensitiveW(s, L"http:") ||
        startsWithInsensitiveW(s, L"https:") ||
        startsWithInsensitiveW(s, L"mailto:")) {
        return true;
    }
    return false;
}

/// 校验并规范化单条绝对本地路径或 UNC 路径；非合法真实文件系统路径返回空串
std::wstring normalizeValidatedAbsolutePathW(std::wstring_view rawToken) {
    std::wstring s = trimAndCleanTokenW(rawToken);
    if (s.empty() || isVirtualOrNonFilesystemPathW(s)) {
        return {};
    }

    for (wchar_t& ch : s) {
        if (ch == L'/') ch = L'\\';
    }

    // 1. 本地盘符绝对路径：X:\...
    if (s.size() >= 3 && isAsciiAlphaW(s[0]) && s[1] == L':' && s[2] == L'\\') {
        if (hasForbiddenPathCharsW(s, 2)) {
            return {};
        }
        while (s.size() > 3 && s.back() == L'\\') {
            s.pop_back();
        }
        return s;
    }

    // 2. UNC 网络共享路径：\\server\share...
    if (s.size() >= 5 && s[0] == L'\\' && s[1] == L'\\' && s[2] != L'\\') {
        if (hasForbiddenPathCharsW(s, 2)) {
            return {};
        }
        const size_t shareSep = s.find(L'\\', 2);
        if (shareSep == std::wstring::npos || shareSep <= 2 || shareSep + 1 >= s.size()) {
            return {};
        }
        if (s[shareSep + 1] == L'\\') {
            return {};
        }
        while (s.size() > shareSep + 2 && s.back() == L'\\') {
            s.pop_back();
        }
        return s;
    }

    return {};
}

bool pathExistsForXyplorerFast(const std::wstring& path) noexcept {
    if (path.empty()) return false;
    // UNC 共享路径不执行可能引发秒级 SMB 超时的同步磁盘探测
    if (path.size() >= 4 && path[0] == L'\\' && path[1] == L'\\') {
        return true;
    }
    return GetFileAttributesW(path.c_str()) != INVALID_FILE_ATTRIBUTES;
}

bool directoryExistsForXyplorerFast(const std::wstring& path) noexcept {
    if (path.empty()) return false;
    if (path.size() >= 4 && path[0] == L'\\' && path[1] == L'\\') {
        return true;
    }
    const DWORD attrs = GetFileAttributesW(path.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
}

void pushUniqueCaseInsensitiveW(std::vector<std::wstring>& list, std::wstring candidate) {
    if (candidate.empty()) return;
    for (const auto& existing : list) {
        if (equalsInsensitiveW(existing, candidate)) {
            return;
        }
    }
    list.push_back(std::move(candidate));
}

bool looksLikeNarrowAbsolutePath(const uint8_t* bytes, size_t len) noexcept {
    if (!bytes || len < 3) return false;
    for (size_t i = 0; i < len; ++i) {
        if (bytes[i] == 0) {
            return false;
        }
    }
    size_t idx = 0;
    while (idx < len && (bytes[idx] == ' ' || bytes[idx] == '\t' || bytes[idx] == '\r' ||
                         bytes[idx] == '\n' || bytes[idx] == '"')) {
        ++idx;
    }
    if (idx + 3 <= len) {
        const uint8_t c0 = bytes[idx];
        const uint8_t c1 = bytes[idx + 1];
        const uint8_t c2 = bytes[idx + 2];
        const bool alpha = (c0 >= 'A' && c0 <= 'Z') || (c0 >= 'a' && c0 <= 'z');
        if (alpha && c1 == ':' && (c2 == '\\' || c2 == '/')) {
            return true;
        }
        if (c0 == '\\' && c1 == '\\' && c2 != '\\') {
            return true;
        }
    }
    return false;
}

std::wstring decodeNarrowFallback(const uint8_t* bytes, size_t len) {
    if (!bytes || len == 0) return {};
    while (len > 0 && bytes[len - 1] == 0) {
        --len;
    }
    if (len == 0) return {};

    const char* raw = reinterpret_cast<const char*>(bytes);
    const int utf8Chars = MultiByteToWideChar(
        CP_UTF8, MB_ERR_INVALID_CHARS, raw, static_cast<int>(len), nullptr, 0);
    if (utf8Chars > 0) {
        std::wstring out(static_cast<size_t>(utf8Chars), L'\0');
        MultiByteToWideChar(
            CP_UTF8, MB_ERR_INVALID_CHARS, raw, static_cast<int>(len), out.data(), utf8Chars);
        return out;
    }

    const int acpChars = MultiByteToWideChar(
        CP_ACP, 0, raw, static_cast<int>(len), nullptr, 0);
    if (acpChars > 0) {
        std::wstring out(static_cast<size_t>(acpChars), L'\0');
        MultiByteToWideChar(
            CP_ACP, 0, raw, static_cast<int>(len), out.data(), acpChars);
        return out;
    }
    return {};
}

std::wstring getWindowClassNameW(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return {};
    wchar_t buf[128]{};
    const int len = GetClassNameW(hwnd, buf, static_cast<int>(std::size(buf)));
    return len > 0 ? std::wstring(buf, static_cast<size_t>(len)) : std::wstring{};
}

std::wstring getWindowProcessNameLowerW(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return {};
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (pid == 0) return {};

    HANDLE proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!proc) return {};

    wchar_t pathBuf[MAX_PATH * 2]{};
    DWORD sz = static_cast<DWORD>(std::size(pathBuf));
    std::wstring result;
    if (QueryFullProcessImageNameW(proc, 0, pathBuf, &sz) && sz > 0) {
        std::wstring_view full(pathBuf, sz);
        const size_t slash = full.find_last_of(L"\\/");
        const std::wstring_view base =
            (slash != std::wstring_view::npos) ? full.substr(slash + 1) : full;
        result.assign(base.begin(), base.end());
        std::transform(result.begin(), result.end(), result.begin(),
                       [](wchar_t ch) { return static_cast<wchar_t>(std::towlower(ch)); });
    }
    CloseHandle(proc);
    return result;
}

LRESULT CALLBACK xyplorerReplyWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (msg == WM_COPYDATA) {
        auto* ctx = reinterpret_cast<XyplorerCopyDataReplyContext*>(
            GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        const auto* cds = reinterpret_cast<const COPYDATASTRUCT*>(lParam);
        if (ctx && !ctx->received && cds &&
            cds->cbData <= XyplorerIntegrationClient::kMaxReplyBytes) {
            if (cds->cbData == 0 || cds->lpData == nullptr) {
                ctx->decodedText.clear();
            } else {
                ctx->decodedText = XyplorerIntegrationClient::decodeCopyDataReplyBytes(
                    cds->lpData, cds->cbData);
            }
            ctx->received = true;
            return TRUE;
        }
        return FALSE;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

bool ensureXyplorerReplyWindowClassRegistered() noexcept {
    static std::atomic<bool> s_registered{false};
    if (s_registered.load(std::memory_order_acquire)) {
        return true;
    }
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = xyplorerReplyWndProc;
    wc.hInstance = GetModuleHandleW(nullptr);
    wc.lpszClassName = kXyplorerReplyWndClass;
    if (RegisterClassExW(&wc) || GetLastError() == ERROR_CLASS_ALREADY_EXISTS) {
        s_registered.store(true, std::memory_order_release);
        return true;
    }
    return false;
}

struct ExchangeScriptResult {
    bool received = false;
    std::wstring replyText;
};

ExchangeScriptResult exchangeScriptViaCopyData(
    HWND targetHwnd,
    std::wstring (*scriptBuilder)(HWND),
    UINT timeoutMs) {
    ExchangeScriptResult res{};
    if (!targetHwnd || !IsWindow(targetHwnd) || !scriptBuilder) {
        return res;
    }
    if (!ensureXyplorerReplyWindowClassRegistered()) {
        return res;
    }

    XyplorerCopyDataReplyContext ctx{};
    HWND replyHwnd = CreateWindowExW(
        0,
        kXyplorerReplyWndClass,
        L"",
        0,
        0, 0, 0, 0,
        HWND_MESSAGE,
        nullptr,
        GetModuleHandleW(nullptr),
        nullptr);
    if (!replyHwnd) {
        return res;
    }

    struct ReplyWndGuard {
        HWND hwnd = nullptr;
        ~ReplyWndGuard() {
            if (hwnd && IsWindow(hwnd)) {
                DestroyWindow(hwnd);
            }
        }
    } wndGuard{replyHwnd};

    SetWindowLongPtrW(replyHwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(&ctx));
    // 跨权限 UIPI 放行：Tools3000 提权运行时允许普通权限 XYplorer 向本临时窗口回发 WM_COPYDATA
    CHANGEFILTERSTRUCT filter{sizeof(CHANGEFILTERSTRUCT), 0};
    (void)ChangeWindowMessageFilterEx(replyHwnd, WM_COPYDATA, MSGFLT_ALLOW, &filter);

    const std::wstring scriptW = scriptBuilder(replyHwnd);
    const XyplorerCopyDataPayload payload =
        XyplorerIntegrationClient::encodeScriptCopyDataPayload(scriptW);
    if (payload.scriptW.empty() || payload.cbData == 0) {
        return res;
    }

    COPYDATASTRUCT cds{};
    cds.dwData = payload.dwData;
    cds.cbData = payload.cbData;
    cds.lpData = const_cast<wchar_t*>(payload.scriptW.data());

    const UINT clampedTimeout = std::clamp(
        timeoutMs, 20u, XyplorerIntegrationClient::kCopyDataTimeoutMs * 4u);
    DWORD_PTR sendResult = 0;
    // 必须使用 SMTO_NORMAL（严禁 SMTO_BLOCK）：XYplorer 执行 copydata 回传脚本时会在其 WM_COPYDATA
    // 处理函数内同步 SendMessage 回发给本线程的 replyHwnd，SMTO_BLOCK 会禁止入站消息重入导致跨进程双向死锁超时。
    const LRESULT sendOk = SendMessageTimeoutW(
        targetHwnd,
        WM_COPYDATA,
        reinterpret_cast<WPARAM>(replyHwnd),
        reinterpret_cast<LPARAM>(&cds),
        SMTO_ABORTIFHUNG | SMTO_NORMAL,
        clampedTimeout,
        &sendResult);
    if (sendOk == 0) {
        LOG_DEBUG("XyplorerIntegrationClient: SendMessageTimeoutW failed (err={}, timeoutMs={})",
                  GetLastError(), clampedTimeout);
        return res;
    }

    // 若 XYplorer 在异步调度中稍晚数毫秒回发 WM_COPYDATA，仅在当前私有接收窗上做极短有界等待
    if (!ctx.received) {
        const ULONGLONG deadline = GetTickCount64() + XyplorerIntegrationClient::kAsyncFallbackWaitMs;
        while (!ctx.received) {
            MSG msg{};
            while (PeekMessageW(&msg, replyHwnd, WM_COPYDATA, WM_COPYDATA, PM_REMOVE)) {
                DispatchMessageW(&msg);
            }
            if (ctx.received) {
                break;
            }
            const ULONGLONG now = GetTickCount64();
            if (now >= deadline) {
                break;
            }
            const DWORD remain = static_cast<DWORD>(deadline - now);
            const DWORD waitRes = MsgWaitForMultipleObjects(0, nullptr, FALSE, remain, QS_SENDMESSAGE);
            if (waitRes == WAIT_TIMEOUT || waitRes == WAIT_FAILED) {
                break;
            }
        }
    }

    if (ctx.received) {
        res.received = true;
        res.replyText = std::move(ctx.decodedText);
    }
    return res;
}

}  // namespace

bool XyplorerIntegrationClient::isXyplorerProcessName(std::wstring_view processNameOrPath) noexcept {
    if (processNameOrPath.empty()) return false;
    const size_t slash = processNameOrPath.find_last_of(L"\\/");
    const std::wstring_view base =
        (slash != std::wstring_view::npos) ? processNameOrPath.substr(slash + 1) : processNameOrPath;
    return equalsInsensitiveW(base, L"xyplorer.exe");
}

bool XyplorerIntegrationClient::isXyplorerWindow(
    std::wstring_view rootClass,
    std::wstring_view processNameLower) noexcept {
    // ThunderRT6FormDC 是 VB6 通用窗体类名，必须强绑定 xyplorer.exe 进程名，严禁误伤其它 VB6 程序
    if (!isXyplorerProcessName(processNameLower)) {
        return false;
    }
    if (rootClass.empty()) {
        return false;
    }
    if (rootClass == L"#32770" ||
        rootClass == L"#32768" ||
        equalsInsensitiveW(rootClass, L"tooltips_class32")) {
        return false;
    }
    return equalsInsensitiveW(rootClass, L"ThunderRT6FormDC") ||
           equalsInsensitiveW(rootClass, L"ThunderRT6Form") ||
           equalsInsensitiveW(rootClass, L"ThunderRT6Main");
}

bool XyplorerIntegrationClient::isXyplorerFileListClass(std::wstring_view focusClass) noexcept {
    if (focusClass.empty()) return false;
    if (WinUtils::isQuickLookTextInputOrImeClass(focusClass)) {
        return false;
    }
    // 明确排除目录树、按钮、复选框、富文本框、驱动器/目录旧式下拉框及表头/标签栏
    if (equalsInsensitiveW(focusClass, L"SysTreeView32") ||
        equalsInsensitiveW(focusClass, L"ThunderRT6TreeView") ||
        equalsInsensitiveW(focusClass, L"Button") ||
        equalsInsensitiveW(focusClass, L"ThunderRT6CommandButton") ||
        equalsInsensitiveW(focusClass, L"ThunderRT6CheckBox") ||
        equalsInsensitiveW(focusClass, L"ThunderRT6OptionButton") ||
        equalsInsensitiveW(focusClass, L"ThunderRT6RTB") ||
        equalsInsensitiveW(focusClass, L"ThunderRT6DriveListBox") ||
        equalsInsensitiveW(focusClass, L"ThunderRT6DirListBox") ||
        equalsInsensitiveW(focusClass, L"SysHeader32") ||
        equalsInsensitiveW(focusClass, L"ToolbarWindow32") ||
        equalsInsensitiveW(focusClass, L"msctls_statusbar32") ||
        equalsInsensitiveW(focusClass, L"SysTabControl32")) {
        return false;
    }
    return equalsInsensitiveW(focusClass, L"SysListView32") ||
           equalsInsensitiveW(focusClass, L"ThunderRT6ListView") ||
           equalsInsensitiveW(focusClass, L"ListView20WndClass") ||
           equalsInsensitiveW(focusClass, L"ListViewWndClass") ||
           equalsInsensitiveW(focusClass, L"ThunderRT6PictureBoxDC") ||
           equalsInsensitiveW(focusClass, L"ThunderRT6PictureBox") ||
           equalsInsensitiveW(focusClass, L"ThunderRT6UserControlDC") ||
           equalsInsensitiveW(focusClass, L"ThunderRT6UserControl") ||
           equalsInsensitiveW(focusClass, L"ThunderRT6Frame") ||
           equalsInsensitiveW(focusClass, L"ThunderRT6FormDC") ||
           equalsInsensitiveW(focusClass, L"ThunderRT6Form") ||
           equalsInsensitiveW(focusClass, L"ThunderRT6Main");
}

bool XyplorerIntegrationClient::evaluateFastPath(
    std::wstring_view rootClass,
    std::wstring_view processNameLower,
    std::wstring_view focusClass,
    bool hasCaret,
    bool inMenuMode) noexcept {
    if (hasCaret || inMenuMode) return false;
    if (!isXyplorerWindow(rootClass, processNameLower)) return false;
    if (focusClass.empty()) return false;
    if (WinUtils::isQuickLookTextInputOrImeClass(focusClass)) return false;
    return isXyplorerFileListClass(focusClass);
}

bool XyplorerIntegrationClient::isXyplorerMainWindow(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return false;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (!root) root = hwnd;
    const std::wstring rootClass = getWindowClassNameW(root);
    const std::wstring procLower = getWindowProcessNameLowerW(root);
    return isXyplorerWindow(rootClass, procLower);
}

std::wstring XyplorerIntegrationClient::buildSelectedItemsQueryScript(HWND replyHwnd) {
    if (!replyHwnd) return {};
    const auto hwndValue = static_cast<unsigned long long>(reinterpret_cast<std::uintptr_t>(replyHwnd));
    // 使用局部变量 $r 中转并以双引号包裹 "$r"，彻底免疫文件名含逗号/空格/分号/中文的脚本参数截断风险
    std::wstring script;
    script.reserve(128);
    script.append(L"::$r = get(\"SelectedItemsPathNames\", \"");
    script.push_back(kPathDelimiter);
    script.append(L"\"); if ($r == \"\") { $r = \"<curitem>\"; } copydata ");
    script.append(std::to_wstring(hwndValue));
    script.append(L", \"$r\", 2;");
    return script;
}

std::wstring XyplorerIntegrationClient::buildActivePathQueryScript(HWND replyHwnd) {
    if (!replyHwnd) return {};
    const auto hwndValue = static_cast<unsigned long long>(reinterpret_cast<std::uintptr_t>(replyHwnd));
    std::wstring script;
    script.reserve(96);
    script.append(L"::$r = \"<curpath>\"; copydata ");
    script.append(std::to_wstring(hwndValue));
    script.append(L", \"$r\", 2;");
    return script;
}

XyplorerCopyDataPayload XyplorerIntegrationClient::encodeScriptCopyDataPayload(std::wstring_view scriptW) {
    XyplorerCopyDataPayload payload{};
    if (scriptW.empty()) {
        return payload;
    }
    payload.dwData = kRemoteScriptDwData;
    if (scriptW.size() >= 2 && scriptW[0] == L':' && scriptW[1] == L':') {
        payload.scriptW.assign(scriptW.begin(), scriptW.end());
    } else {
        payload.scriptW.reserve(scriptW.size() + 2);
        payload.scriptW.append(L"::");
        payload.scriptW.append(scriptW.begin(), scriptW.end());
    }
    const size_t byteCount = payload.scriptW.size() * sizeof(wchar_t);
    if (byteCount == 0 || byteCount > kMaxReplyBytes) {
        return {};
    }
    payload.cbData = static_cast<DWORD>(byteCount);
    return payload;
}

std::wstring XyplorerIntegrationClient::decodeCopyDataReplyBytes(const void* data, DWORD cbData) {
    if (!data || cbData == 0 || cbData > kMaxReplyBytes) {
        return {};
    }
    const auto* bytes = static_cast<const uint8_t*>(data);
    const size_t byteLen = static_cast<size_t>(cbData);

    // 兼容极少数窄字符 ASCII/UTF-8 回包（奇数字节或无 NUL 且以窄字节绝对路径开头）
    if ((byteLen % sizeof(wchar_t)) != 0 || looksLikeNarrowAbsolutePath(bytes, byteLen)) {
        return decodeNarrowFallback(bytes, byteLen);
    }

    const size_t wideCount = byteLen / sizeof(wchar_t);
    std::wstring out(wideCount, L'\0');
    // 使用 memcpy 拷贝避免跨架构 (ARM64) 未对齐指针 UB
    std::memcpy(out.data(), bytes, wideCount * sizeof(wchar_t));
    while (!out.empty() && out.back() == L'\0') {
        out.pop_back();
    }
    return out;
}

std::vector<std::wstring> XyplorerIntegrationClient::parseSelectedItemsReply(
    std::wstring_view rawReply,
    bool requireExistingOnDisk) {
    std::vector<std::wstring> results;
    if (rawReply.empty()) {
        return results;
    }

    size_t start = 0;
    while (start <= rawReply.size()) {
        size_t end = start;
        while (end < rawReply.size() &&
               rawReply[end] != kPathDelimiter &&
               rawReply[end] != L'\r' &&
               rawReply[end] != L'\n') {
            ++end;
        }
        const std::wstring_view token = rawReply.substr(start, end - start);
        std::wstring normalized = normalizeValidatedAbsolutePathW(token);
        if (!normalized.empty() &&
            (!requireExistingOnDisk || pathExistsForXyplorerFast(normalized))) {
            pushUniqueCaseInsensitiveW(results, std::move(normalized));
        }
        if (end >= rawReply.size()) {
            break;
        }
        start = end + 1;
    }
    return results;
}

std::wstring XyplorerIntegrationClient::parseActivePathReply(
    std::wstring_view rawReply,
    bool requireExistingOnDisk) {
    if (rawReply.empty()) return {};
    // 仅取首行非空路径
    size_t cut = rawReply.find_first_of(L"\r\n|");
    const std::wstring_view first =
        (cut == std::wstring_view::npos) ? rawReply : rawReply.substr(0, cut);
    std::wstring normalized = normalizeValidatedAbsolutePathW(first);
    if (normalized.empty()) return {};
    if (requireExistingOnDisk && !directoryExistsForXyplorerFast(normalized)) {
        return {};
    }
    return normalized;
}

XyplorerSelectionReply XyplorerIntegrationClient::querySelectedItems(
    HWND xyHwnd,
    UINT timeoutMs,
    bool requireExistingOnDisk) {
    XyplorerSelectionReply out{};
    if (!xyHwnd || !IsWindow(xyHwnd)) {
        return out;
    }
    HWND root = GetAncestor(xyHwnd, GA_ROOT);
    if (!root) root = xyHwnd;
    if (!isXyplorerMainWindow(root)) {
        return out;
    }

    const ExchangeScriptResult exchange = exchangeScriptViaCopyData(
        root, &XyplorerIntegrationClient::buildSelectedItemsQueryScript, timeoutMs);
    if (!exchange.received) {
        return out;
    }
    out.ipcSucceeded = true;
    out.rawReply = exchange.replyText;
    out.selectedPaths = parseSelectedItemsReply(out.rawReply, requireExistingOnDisk);
    return out;
}

std::optional<std::wstring> XyplorerIntegrationClient::queryActiveFolder(
    HWND xyHwnd,
    UINT timeoutMs) {
    if (!xyHwnd || !IsWindow(xyHwnd)) {
        return std::nullopt;
    }
    HWND root = GetAncestor(xyHwnd, GA_ROOT);
    if (!root) root = xyHwnd;
    if (!isXyplorerMainWindow(root)) {
        return std::nullopt;
    }

    const ExchangeScriptResult exchange = exchangeScriptViaCopyData(
        root, &XyplorerIntegrationClient::buildActivePathQueryScript, timeoutMs);
    if (!exchange.received || exchange.replyText.empty()) {
        return std::nullopt;
    }
    std::wstring activeDir = parseActivePathReply(exchange.replyText, /*requireExistingOnDisk=*/true);
    if (activeDir.empty()) {
        return std::nullopt;
    }
    return activeDir;
}

XyplorerSelectionReply XyplorerIntegrationClient::exchangeSelectedItemsWithTestWindow(
    HWND targetHwnd,
    UINT timeoutMs,
    bool requireExistingOnDisk) {
    XyplorerSelectionReply out{};
    if (!targetHwnd || !IsWindow(targetHwnd)) {
        return out;
    }
    const ExchangeScriptResult exchange = exchangeScriptViaCopyData(
        targetHwnd, &XyplorerIntegrationClient::buildSelectedItemsQueryScript, timeoutMs);
    if (!exchange.received) {
        return out;
    }
    out.ipcSucceeded = true;
    out.rawReply = exchange.replyText;
    out.selectedPaths = parseSelectedItemsReply(out.rawReply, requireExistingOnDisk);
    return out;
}

}  // namespace tools3000::core
