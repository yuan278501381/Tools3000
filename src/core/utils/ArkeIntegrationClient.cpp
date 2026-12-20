// ─────────────────────────────────────────────────────────────────────────────
// ArkeIntegrationClient.cpp — Arke 文件管理器官方 v1 集成协议客户端实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/ArkeIntegrationClient.h"
#include "core/logger/Logger.h"

#include <nlohmann/json.hpp>

#include <algorithm>
#include <atomic>
#include <cctype>
#include <cstring>
#include <cwctype>

namespace tools3000::core {

namespace {

constexpr const wchar_t* kArkeMainClass = L"ArkeWindow";
constexpr const wchar_t* kArkeReplyWndClass = L"Tools3000_ArkeCopyDataReplyWnd";

struct CopyDataReplyContext {
    std::string replyUtf8;
    bool received = false;
};

LRESULT CALLBACK arkeReplyWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (msg == WM_COPYDATA) {
        auto* ctx = reinterpret_cast<CopyDataReplyContext*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        const auto* cds = reinterpret_cast<const COPYDATASTRUCT*>(lParam);
        if (ctx && !ctx->received && cds &&
            cds->dwData == ArkeIntegrationClient::kCopyDataTag &&
            cds->lpData != nullptr &&
            cds->cbData > 0 &&
            cds->cbData <= ArkeIntegrationClient::kMaxReplyBytes) {
            ctx->replyUtf8.assign(static_cast<const char*>(cds->lpData), static_cast<size_t>(cds->cbData));
            ctx->received = true;
            return TRUE;
        }
        return FALSE;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

bool ensureArkeReplyWindowClassRegistered() noexcept {
    static std::atomic<bool> s_registered{false};
    if (s_registered.load(std::memory_order_acquire)) {
        return true;
    }
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = arkeReplyWndProc;
    wc.hInstance = GetModuleHandleW(nullptr);
    wc.lpszClassName = kArkeReplyWndClass;
    if (RegisterClassExW(&wc) || GetLastError() == ERROR_CLASS_ALREADY_EXISTS) {
        s_registered.store(true, std::memory_order_release);
        return true;
    }
    return false;
}

std::wstring currentUserNameW() {
    wchar_t envBuf[256]{};
    const DWORD envLen = GetEnvironmentVariableW(L"USERNAME", envBuf, static_cast<DWORD>(std::size(envBuf)));
    if (envLen > 0 && envLen < std::size(envBuf)) {
        return std::wstring(envBuf, envLen);
    }
    wchar_t apiBuf[256]{};
    DWORD apiLen = static_cast<DWORD>(std::size(apiBuf));
    if (GetUserNameW(apiBuf, &apiLen) && apiLen > 1) {
        return std::wstring(apiBuf, apiLen - 1);
    }
    return {};
}

bool parseHexHwndValue(std::string_view raw, uint64_t& outVal) noexcept {
    if (raw.size() < 3) return false;
    if (raw[0] != '0' || (raw[1] != 'x' && raw[1] != 'X')) return false;
    uint64_t val = 0;
    for (size_t i = 2; i < raw.size(); ++i) {
        const unsigned char c = static_cast<unsigned char>(raw[i]);
        uint64_t digit = 0;
        if (c >= '0' && c <= '9') {
            digit = static_cast<uint64_t>(c - '0');
        } else if (c >= 'a' && c <= 'f') {
            digit = static_cast<uint64_t>(10 + (c - 'a'));
        } else if (c >= 'A' && c <= 'F') {
            digit = static_cast<uint64_t>(10 + (c - 'A'));
        } else {
            return false;
        }
        if (val > (UINT64_MAX >> 4)) return false;
        val = (val << 4) | digit;
    }
    outVal = val;
    return true;
}

std::string normalizeFolderPathUtf8(std::string_view raw) {
    std::string out(raw);
    while (!out.empty() && std::isspace(static_cast<unsigned char>(out.front()))) out.erase(out.begin());
    while (!out.empty() && std::isspace(static_cast<unsigned char>(out.back()))) out.pop_back();
    if (out.empty()) return {};
    for (char& ch : out) {
        if (ch == '/') ch = '\\';
    }
    while (out.size() > 3 && out.back() == '\\') {
        out.pop_back();
    }
    return out;
}

std::string joinPathUtf8(std::string_view folder, std::string_view item) {
    if (item.empty()) return {};
    // 若已是绝对磁盘路径或 UNC 路径，直接规范化返回
    if ((item.size() >= 3 && std::isalpha(static_cast<unsigned char>(item[0])) && item[1] == ':' &&
         (item[2] == '\\' || item[2] == '/')) ||
        (item.size() >= 4 && item[0] == '\\' && item[1] == '\\')) {
        return normalizeFolderPathUtf8(item);
    }
    if (folder.empty()) return {};
    std::string joined(folder);
    if (joined.back() != '\\' && joined.back() != '/') {
        joined.push_back('\\');
    }
    joined.append(item);
    return normalizeFolderPathUtf8(joined);
}

void pushUniqueCaseInsensitiveUtf8(std::vector<std::string>& list, const std::string& candidate) {
    if (candidate.empty()) return;
    for (const auto& existing : list) {
        if (existing.size() == candidate.size()) {
            bool eq = true;
            for (size_t i = 0; i < existing.size(); ++i) {
                if (std::tolower(static_cast<unsigned char>(existing[i])) !=
                    std::tolower(static_cast<unsigned char>(candidate[i]))) {
                    eq = false;
                    break;
                }
            }
            if (eq) return;
        }
    }
    list.push_back(candidate);
}

/// 通道 1：通过 Arke 单实例命名管道执行只读 state 查询（同进程 PID 强校验 + 有界超时，免疫 UIPI）
std::optional<std::string> queryViaNamedPipe(HWND arkeHwnd, std::string_view requestJsonUtf8) {
    DWORD ownerPid = 0;
    if (GetWindowThreadProcessId(arkeHwnd, &ownerPid) == 0 || ownerPid == 0) {
        return std::nullopt;
    }

    DWORD sessionId = 0;
    if (!ProcessIdToSessionId(GetCurrentProcessId(), &sessionId)) {
        return std::nullopt;
    }
    const std::wstring username = currentUserNameW();
    if (username.empty()) {
        return std::nullopt;
    }
    const std::wstring pipePath = ArkeIntegrationClient::buildPipePath(sessionId, username);
    if (pipePath.empty()) {
        return std::nullopt;
    }

    HANDLE hPipe = CreateFileW(
        pipePath.c_str(),
        GENERIC_READ | GENERIC_WRITE,
        0,
        nullptr,
        OPEN_EXISTING,
        FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
        nullptr);
    if (hPipe == INVALID_HANDLE_VALUE) {
        if (GetLastError() == ERROR_PIPE_BUSY &&
            WaitNamedPipeW(pipePath.c_str(), ArkeIntegrationClient::kPipeConnectTimeoutMs)) {
            hPipe = CreateFileW(
                pipePath.c_str(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                nullptr,
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                nullptr);
        }
    }
    if (hPipe == INVALID_HANDLE_VALUE) {
        return std::nullopt;
    }

    struct HandleGuard {
        HANDLE h = INVALID_HANDLE_VALUE;
        ~HandleGuard() {
            if (h != INVALID_HANDLE_VALUE && h != nullptr) {
                CloseHandle(h);
            }
        }
    } pipeGuard{hPipe};

    ULONG serverPid = 0;
    if (!GetNamedPipeServerProcessId(hPipe, &serverPid) || serverPid != ownerPid) {
        return std::nullopt;
    }

    DWORD readMode = PIPE_READMODE_MESSAGE;
    (void)SetNamedPipeHandleState(hPipe, &readMode, nullptr, nullptr);

    // Arke --api 管道帧格式：UTF-16LE "api\0<json>\0"
    int wideLen = MultiByteToWideChar(
        CP_UTF8, 0, requestJsonUtf8.data(), static_cast<int>(requestJsonUtf8.size()), nullptr, 0);
    if (wideLen <= 0) {
        return std::nullopt;
    }
    std::wstring wideJson(static_cast<size_t>(wideLen), L'\0');
    MultiByteToWideChar(
        CP_UTF8, 0, requestJsonUtf8.data(), static_cast<int>(requestJsonUtf8.size()), wideJson.data(), wideLen);

    std::wstring frameW;
    frameW.reserve(4 + wideJson.size() + 1);
    frameW.append(L"api", 3);
    frameW.push_back(L'\0');
    frameW.append(wideJson);
    frameW.push_back(L'\0');

    const DWORD frameBytes = static_cast<DWORD>(frameW.size() * sizeof(wchar_t));
    HANDLE hEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!hEvent) {
        return std::nullopt;
    }
    HandleGuard eventGuard{hEvent};

    auto waitIo = [&](OVERLAPPED& ov, DWORD& transferred) -> bool {
        const DWORD waitRes = WaitForSingleObject(hEvent, ArkeIntegrationClient::kPipeIoTimeoutMs);
        if (waitRes != WAIT_OBJECT_0) {
            CancelIoEx(hPipe, &ov);
            DWORD dummy = 0;
            GetOverlappedResult(hPipe, &ov, &dummy, TRUE);
            return false;
        }
        return GetOverlappedResult(hPipe, &ov, &transferred, FALSE) != FALSE;
    };

    OVERLAPPED writeOv{};
    writeOv.hEvent = hEvent;
    DWORD written = 0;
    if (!WriteFile(hPipe, frameW.data(), frameBytes, &written, &writeOv)) {
        const DWORD err = GetLastError();
        if (err != ERROR_IO_PENDING || !waitIo(writeOv, written)) {
            return std::nullopt;
        }
    }
    if (written != frameBytes) {
        return std::nullopt;
    }

    std::string reply;
    char chunk[4096];
    for (;;) {
        ResetEvent(hEvent);
        OVERLAPPED readOv{};
        readOv.hEvent = hEvent;
        DWORD bytesRead = 0;
        BOOL ok = ReadFile(hPipe, chunk, static_cast<DWORD>(sizeof(chunk)), &bytesRead, &readOv);
        DWORD err = ok ? ERROR_SUCCESS : GetLastError();
        if (!ok && err == ERROR_IO_PENDING) {
            ok = waitIo(readOv, bytesRead);
            err = ok ? ERROR_SUCCESS : GetLastError();
        }
        if (bytesRead > 0) {
            if (reply.size() + bytesRead > ArkeIntegrationClient::kMaxReplyBytes) {
                return std::nullopt;
            }
            reply.append(chunk, bytesRead);
        }
        if (ok) {
            break;
        }
        if (err == ERROR_MORE_DATA) {
            continue;
        }
        return std::nullopt;
    }
    if (reply.empty()) {
        return std::nullopt;
    }
    return reply;
}

/// 通道 2：官方标准 WM_COPYDATA 同步请求/回复通道（含跨提权 UIPI 放行）
std::optional<std::string> exchangeViaCopyData(HWND arkeHwnd, std::string_view requestJsonUtf8) {
    if (!ArkeIntegrationClient::isArkeMainWindow(arkeHwnd) || requestJsonUtf8.empty()) {
        return std::nullopt;
    }
    if (!ensureArkeReplyWindowClassRegistered()) {
        return std::nullopt;
    }

    CopyDataReplyContext ctx{};
    HWND replyHwnd = CreateWindowExW(
        0,
        kArkeReplyWndClass,
        L"",
        0,
        0, 0, 0, 0,
        HWND_MESSAGE,
        nullptr,
        GetModuleHandleW(nullptr),
        nullptr);
    if (!replyHwnd) {
        return std::nullopt;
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
    // 关键 UIPI 放行：Tools3000 常以管理员权限运行，必须允许普通权限 Arke 向此临时窗口回发 WM_COPYDATA
    CHANGEFILTERSTRUCT filter{sizeof(CHANGEFILTERSTRUCT), 0};
    (void)ChangeWindowMessageFilterEx(replyHwnd, WM_COPYDATA, MSGFLT_ALLOW, &filter);

    COPYDATASTRUCT cds{};
    cds.dwData = ArkeIntegrationClient::kCopyDataTag;
    cds.cbData = static_cast<DWORD>(requestJsonUtf8.size());
    cds.lpData = const_cast<char*>(requestJsonUtf8.data());

    DWORD_PTR accepted = 0;
    const LRESULT sendOk = SendMessageTimeoutW(
        arkeHwnd,
        WM_COPYDATA,
        reinterpret_cast<WPARAM>(replyHwnd),
        reinterpret_cast<LPARAM>(&cds),
        SMTO_ABORTIFHUNG,
        ArkeIntegrationClient::kCopyDataTimeoutMs,
        &accepted);
    if (sendOk == 0 || accepted == 0 || !ctx.received || ctx.replyUtf8.empty()) {
        return std::nullopt;
    }
    return ctx.replyUtf8;
}

}  // namespace

bool ArkeIntegrationClient::isArkeMainWindow(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return false;
    wchar_t cls[64]{};
    const int len = GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls)));
    return len == 10 && std::wcsncmp(cls, kArkeMainClass, 10) == 0;
}

HWND ArkeIntegrationClient::findMainWindow() noexcept {
    HWND fallbackHidden = nullptr;
    HWND fallbackIconic = nullptr;
    HWND cur = nullptr;
    while ((cur = FindWindowExW(nullptr, cur, kArkeMainClass, nullptr)) != nullptr) {
        if (!isArkeMainWindow(cur)) continue;
        if (IsWindowVisible(cur)) {
            if (!IsIconic(cur)) return cur;
            if (!fallbackIconic) fallbackIconic = cur;
        } else if (!fallbackHidden) {
            fallbackHidden = cur;
        }
    }
    return fallbackIconic ? fallbackIconic : fallbackHidden;
}

bool ArkeIntegrationClient::shouldUseIntegrationSelect(
    std::string_view resolvedManagerId,
    bool revealInParent,
    std::wstring_view fileName) noexcept {
    return resolvedManagerId == "arke" && revealInParent && !fileName.empty();
}

std::wstring ArkeIntegrationClient::buildPipePath(DWORD sessionId, std::wstring_view username) {
    if (username.empty()) return {};
    std::wstring path = L"\\\\.\\pipe\\arke.";
    path += std::to_wstring(sessionId);
    path.push_back(L'.');
    path.append(username);
    return path;
}

std::string ArkeIntegrationClient::buildStateRequestJson(bool includeSelection) {
    return includeSelection
        ? std::string(R"({"v":1,"cmd":"state","selection":true})")
        : std::string(R"({"v":1,"cmd":"state","selection":false})");
}

std::string ArkeIntegrationClient::buildOpenFolderRequestJson(
    std::string_view folderPathUtf8,
    const std::vector<std::string>& selectNamesUtf8,
    bool newTab) {
    nlohmann::json req = {
        {"v", 1},
        {"cmd", "open"},
        {"path", std::string(folderPathUtf8)}
    };
    if (newTab) {
        req["new_tab"] = true;
    }
    if (!selectNamesUtf8.empty()) {
        nlohmann::json arr = nlohmann::json::array();
        for (const auto& name : selectNamesUtf8) {
            if (!name.empty()) {
                arr.push_back(name);
            }
        }
        if (!arr.empty()) {
            req["select"] = std::move(arr);
        }
    }
    return req.dump();
}

ArkeStateSnapshot ArkeIntegrationClient::parseStateReplyJson(
    std::string_view replyJsonUtf8,
    HWND targetHwnd) {
    ArkeStateSnapshot snap{};
    if (replyJsonUtf8.empty()) return snap;

    const auto doc = nlohmann::json::parse(replyJsonUtf8.begin(), replyJsonUtf8.end(), nullptr, false);
    if (doc.is_discarded() || !doc.is_object()) return snap;
    if (doc.value("v", 0) != 1) return snap;
    if (doc.contains("error") && !doc["error"].is_null()) return snap;
    if (!doc.contains("windows") || !doc["windows"].is_array()) return snap;

    snap.valid = true;
    const auto& windows = doc["windows"];
    const uint64_t targetVal = static_cast<uint64_t>(reinterpret_cast<std::uintptr_t>(targetHwnd));

    auto extractPaneFolder = [](const nlohmann::json& pane) -> std::string {
        if (!pane.is_object() || !pane.contains("location") || !pane["location"].is_object()) {
            return {};
        }
        const auto& loc = pane["location"];
        if (loc.value("kind", std::string{}) != "folder") {
            return {};
        }
        return normalizeFolderPathUtf8(loc.value("path", std::string{}));
    };

    const nlohmann::json* chosenWindow = nullptr;
    const nlohmann::json* activeFallbackWindow = nullptr;

    for (const auto& win : windows) {
        if (!win.is_object()) continue;
        if (targetHwnd != nullptr && win.contains("hwnd") && win["hwnd"].is_string()) {
            uint64_t parsedHwnd = 0;
            if (parseHexHwndValue(win["hwnd"].get_ref<const std::string&>(), parsedHwnd) &&
                parsedHwnd == targetVal) {
                chosenWindow = &win;
                snap.matchedTargetWindow = true;
                break;
            }
        }
        if (!activeFallbackWindow && win.value("active", false)) {
            activeFallbackWindow = &win;
        }
    }
    if (!chosenWindow) {
        chosenWindow = activeFallbackWindow;
    }
    if (!chosenWindow && !windows.empty() && windows[0].is_object()) {
        chosenWindow = &windows[0];
    }

    // 1. 提取目标窗口当前激活标签页的活动分栏路径与可选选中项
    if (chosenWindow && chosenWindow->contains("tabs") && (*chosenWindow)["tabs"].is_array()) {
        const nlohmann::json* activeTab = nullptr;
        for (const auto& tab : (*chosenWindow)["tabs"]) {
            if (tab.is_object() && tab.value("active", false)) {
                activeTab = &tab;
                break;
            }
        }
        if (activeTab && activeTab->contains("panes") && (*activeTab)["panes"].is_array()) {
            const nlohmann::json* activePane = nullptr;
            for (const auto& pane : (*activeTab)["panes"]) {
                if (pane.is_object() && pane.value("active", false)) {
                    activePane = &pane;
                    break;
                }
            }
            if (!activePane && !(*activeTab)["panes"].empty() && (*activeTab)["panes"][0].is_object()) {
                activePane = &(*activeTab)["panes"][0];
            }
            if (activePane) {
                snap.activeFolderUtf8 = extractPaneFolder(*activePane);
                if (!snap.activeFolderUtf8.empty()) {
                    pushUniqueCaseInsensitiveUtf8(snap.allOpenFoldersUtf8, snap.activeFolderUtf8);
                }
                if (activePane->contains("selection") && (*activePane)["selection"].is_array()) {
                    for (const auto& sel : (*activePane)["selection"]) {
                        std::string itemRaw;
                        if (sel.is_string()) {
                            itemRaw = sel.get<std::string>();
                        } else if (sel.is_object()) {
                            itemRaw = sel.value("path", sel.value("name", std::string{}));
                        }
                        const std::string fullSel = joinPathUtf8(snap.activeFolderUtf8, itemRaw);
                        if (!fullSel.empty()) {
                            pushUniqueCaseInsensitiveUtf8(snap.activeSelectionPathsUtf8, fullSel);
                        }
                    }
                }
            }
        }
    }

    // 2. 收集全部窗口 -> 全部标签页 -> 全部双栏的有效目录（优先目标窗口，保持去重顺序）
    auto collectWindowFolders = [&](const nlohmann::json& win) {
        if (!win.is_object() || !win.contains("tabs") || !win["tabs"].is_array()) return;
        for (const auto& tab : win["tabs"]) {
            if (!tab.is_object() || !tab.contains("panes") || !tab["panes"].is_array()) continue;
            for (const auto& pane : tab["panes"]) {
                const std::string folder = extractPaneFolder(pane);
                if (!folder.empty()) {
                    pushUniqueCaseInsensitiveUtf8(snap.allOpenFoldersUtf8, folder);
                }
            }
        }
    };
    if (chosenWindow) {
        collectWindowFolders(*chosenWindow);
    }
    for (const auto& win : windows) {
        if (&win == chosenWindow) continue;
        collectWindowFolders(win);
    }

    return snap;
}

bool ArkeIntegrationClient::parseOkReplyJson(std::string_view replyJsonUtf8) noexcept {
    if (replyJsonUtf8.empty()) return false;
    const auto doc = nlohmann::json::parse(replyJsonUtf8.begin(), replyJsonUtf8.end(), nullptr, false);
    if (doc.is_discarded() || !doc.is_object()) return false;
    if (doc.value("v", 0) != 1) return false;
    if (doc.contains("error") && !doc["error"].is_null()) return false;
    return doc.value("ok", false);
}

ArkeStateSnapshot ArkeIntegrationClient::queryWindowState(HWND arkeHwnd, bool includeSelection) {
    if (!isArkeMainWindow(arkeHwnd)) {
        return {};
    }
    const std::string reqJson = buildStateRequestJson(includeSelection);

    // 1. 优先尝试只读命名管道（跨提权无 UIPI 限制、毫秒级返回）
    if (auto pipeReply = queryViaNamedPipe(arkeHwnd, reqJson); pipeReply.has_value()) {
        auto snap = parseStateReplyJson(*pipeReply, arkeHwnd);
        if (snap.valid && snap.matchedTargetWindow) {
            return snap;
        }
    }

    // 2. 回退官方标准 WM_COPYDATA 通道
    if (auto copyReply = exchangeViaCopyData(arkeHwnd, reqJson); copyReply.has_value()) {
        auto snap = parseStateReplyJson(*copyReply, arkeHwnd);
        if (snap.valid) {
            return snap;
        }
    }
    return {};
}

bool ArkeIntegrationClient::openFolder(
    HWND arkeHwnd,
    std::string_view folderPathUtf8,
    const std::vector<std::string>& selectNamesUtf8,
    bool newTab) {
    if (!isArkeMainWindow(arkeHwnd) || folderPathUtf8.empty()) {
        return false;
    }
    const std::string reqJson = buildOpenFolderRequestJson(folderPathUtf8, selectNamesUtf8, newTab);
    auto copyReply = exchangeViaCopyData(arkeHwnd, reqJson);
    if (!copyReply.has_value()) {
        return false;
    }
    return parseOkReplyJson(*copyReply);
}

}  // namespace tools3000::core
