// ─────────────────────────────────────────────────────────────────────────────
// EverythingIpcClient.cpp — Everything 1.4 IPC 客户端实现
//
// 关键设计（都是「为什么」，不是「是什么」）：
//   1. 窗口归属校验：Tools3000 自己的兼容桥会注册同名窗口类
//      EVERYTHING_TASKBAR_NOTIFICATION，若不校验进程映像名，查询会被发回自己，
//      得到一份「Everything 查不到」的假结果。因此只有 QueryFullProcessImageNameW
//      拿到 Everything.exe 的窗口才算数，拿不到映像名（跨会话/权限不足）一律跳过。
//   2. 回复窗口：Everything 用 SendMessage 回投递 WM_COPYDATA，而线程阻塞在
//      SendMessageTimeout 期间仍会分发收到的 SendMessage，所以窗口必须建在
//      调用线程上；WndProc 只做整块拷贝并立刻返回，解析放到调用方，避免在
//      窗口过程里做重活（Everything 侧 SendMessage 有超时）。
//   3. 严格边界检查：LIST2 负载来自外部进程，dataOffset / 字符串长度都可能
//      被伪造，任何越界都整体判失败，绝不产出半截数据。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "EverythingIpcClient.h"

#include <algorithm>
#include <atomic>
#include <cstring>
#include <iterator>
#include <string_view>

#if __has_include(<spdlog/spdlog.h>)
// 可选 spdlog：没有时静默降级，保证本文件也能零依赖编进主程序侧探测对象。
#include <spdlog/spdlog.h>
#define T3_EV_LOG_INFO(...) spdlog::info(__VA_ARGS__)
#define T3_EV_LOG_WARN(...) spdlog::warn(__VA_ARGS__)
#else
#define T3_EV_LOG_INFO(...) ((void)0)
#define T3_EV_LOG_WARN(...) ((void)0)
#endif

namespace tools3000::service::everything {
namespace ipc {
namespace {

// ── 回复窗口 ─────────────────────────────────────────────────────────────────
constexpr wchar_t kReplyWindowClassName[] = L"Tools3000EverythingReplyWindow";

struct ReplyContext {
    ULONG_PTR expectDwData = 0;
    bool received = false;
    std::vector<uint8_t> payload;
};

LRESULT CALLBACK replyWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (msg == WM_NCCREATE) {
        const auto* cs = reinterpret_cast<const CREATESTRUCTW*>(lParam);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(cs->lpCreateParams));
        return TRUE;
    }
    if (msg == WM_COPYDATA) {
        auto* ctx = reinterpret_cast<ReplyContext*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
        const auto* cds = reinterpret_cast<const COPYDATASTRUCT*>(lParam);
        if (!ctx || !cds) return FALSE;
        // 只认我们填进请求头的回复消息号；其余一律忽略，避免被别的 WM_COPYDATA 污染。
        if (cds->dwData != ctx->expectDwData) return FALSE;
        if (!ctx->received && cds->lpData != nullptr && cds->cbData > 0 &&
            cds->cbData <= kMaxRawReplyBytes) {
            const auto* p = static_cast<const uint8_t*>(cds->lpData);
            // 完整拷贝后立刻返回：Everything 侧的 SendMessage 在等我们的返回值。
            ctx->payload.assign(p, p + cds->cbData);
            ctx->received = true;
        }
        return TRUE;
    }
    if (msg == WM_NCDESTROY) {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

// 模块级原子注册一次：并发查询允许重复调用 RegisterClassExW（后者得到
// ERROR_CLASS_ALREADY_EXISTS），但绝不 UnregisterClass，避免把别的线程正在用的类注销掉。
std::atomic<int> g_replyClassState{0};  // 0=未注册 1=已注册 2=注册失败
std::atomic<HMODULE> g_replyModule{nullptr};

bool ensureReplyClassRegistered() {
    const int state = g_replyClassState.load(std::memory_order_acquire);
    if (state == 1) return true;

    HMODULE mod = nullptr;
    if (!GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS |
                                GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
                            reinterpret_cast<LPCWSTR>(&replyWndProc), &mod) || !mod) {
        mod = GetModuleHandleW(nullptr);
    }
    WNDCLASSEXW wc{sizeof(wc)};
    wc.lpfnWndProc = replyWndProc;
    wc.hInstance = mod;
    wc.lpszClassName = kReplyWindowClassName;
    if (!RegisterClassExW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) {
        g_replyClassState.store(2, std::memory_order_release);
        return false;
    }
    g_replyModule.store(mod, std::memory_order_release);
    g_replyClassState.store(1, std::memory_order_release);
    return true;
}

HWND createReplyWindow(ReplyContext* ctx) {
    if (!ensureReplyClassRegistered()) return nullptr;
    HMODULE mod = g_replyModule.load(std::memory_order_acquire);
    if (!mod) mod = GetModuleHandleW(nullptr);
    // 必须建在调用线程上：线程阻塞在 SendMessageTimeout 时才有人分发回复消息。
    HWND hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, kReplyWindowClassName,
                                L"", WS_POPUP, 0, 0, 0, 0, nullptr, nullptr, mod, ctx);
    if (!hwnd) return nullptr;
    // 允许低完整性进程投递（Everything 若是普通用户、调用方以其他完整性运行时仍可回包）。
    ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, nullptr);
    return hwnd;
}

// 回复未在 SendMessageTimeout 等待期间到达时，按截止时间补抽消息队列。
void pumpUntilReply(const ReplyContext& ctx, ULONGLONG deadline) {
    for (;;) {
        if (ctx.received) return;
        const ULONGLONG now = GetTickCount64();
        if (now >= deadline) return;
        const DWORD remain = static_cast<DWORD>(deadline - now);
        MsgWaitForMultipleObjects(0, nullptr, FALSE, remain, QS_ALLINPUT);
        MSG msg{};
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if (ctx.received) return;
        }
    }
}

// ── 窗口归属校验 ─────────────────────────────────────────────────────────────
bool queryProcessImageName(DWORD pid, std::wstring& out) {
    HANDLE h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!h) {
        h = OpenProcess(PROCESS_QUERY_INFORMATION, FALSE, pid);
        if (!h) return false;
    }
    std::wstring buf(1024, L'\0');
    DWORD size = static_cast<DWORD>(buf.size());
    BOOL ok = QueryFullProcessImageNameW(h, 0, buf.data(), &size);
    DWORD err = ok ? 0 : GetLastError();
    CloseHandle(h);
    if (!ok && err == ERROR_INSUFFICIENT_BUFFER) {
        std::wstring big(32768, L'\0');
        HANDLE h2 = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if (!h2) return false;
        size = static_cast<DWORD>(big.size());
        ok = QueryFullProcessImageNameW(h2, 0, big.data(), &size);
        CloseHandle(h2);
        if (!ok) return false;
        big.resize(size);
        out = std::move(big);
        return true;
    }
    if (!ok) return false;
    buf.resize(size);
    out = std::move(buf);
    return true;
}

bool isEverythingImage(std::wstring_view image) {
    const size_t pos = image.find_last_of(L"\\/");
    const std::wstring_view name = (pos == std::wstring_view::npos) ? image : image.substr(pos + 1);
    return CompareStringOrdinal(name.data(), static_cast<int>(name.size()),
                                kEverythingProcessImageName, -1, TRUE) == CSTR_EQUAL;
}

struct EnumEverythingCtx {
    EverythingWindowInfo* out = nullptr;
    DWORD selfPid = 0;
};

BOOL CALLBACK enumEverythingProc(HWND hwnd, LPARAM lParam) {
    auto* ctx = reinterpret_cast<EnumEverythingCtx*>(lParam);
    if (!ctx || !ctx->out) return FALSE;
    wchar_t cls[128]{};
    if (GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls))) <= 0) return TRUE;
    if (CompareStringOrdinal(cls, -1, kEverythingWindowClassName, -1, TRUE) != CSTR_EQUAL) {
        return TRUE;
    }
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (pid == 0 || pid == ctx->selfPid) return TRUE;
    std::wstring image;
    // 拿不到映像名就跳过：宁可查不到，也不能把请求发给 Tools3000 自己的兼容桥。
    if (!queryProcessImageName(pid, image)) return TRUE;
    if (!isEverythingImage(image)) return TRUE;
    ctx->out->hwnd = hwnd;
    ctx->out->pid = pid;
    ctx->out->processImage = std::move(image);
    return FALSE;
}

// ── LIST2 字段读取器（全程边界检查）──────────────────────────────────────────
struct List2Reader {
    const uint8_t* data = nullptr;
    size_t size = 0;
    size_t cur = 0;

    bool u32(uint32_t& v) {
        if (cur > size || size - cur < sizeof(uint32_t)) return false;
        std::memcpy(&v, data + cur, sizeof(v));
        cur += sizeof(v);
        return true;
    }

    bool u64(uint64_t& v) {
        if (cur > size || size - cur < sizeof(uint64_t)) return false;
        std::memcpy(&v, data + cur, sizeof(v));
        cur += sizeof(v);
        return true;
    }

    bool str(std::wstring& out) {
        uint32_t chars = 0;
        if (!u32(chars)) return false;
        const size_t bytes = static_cast<size_t>(chars) * sizeof(wchar_t);
        // 字符数 + UTF-16 字符 + 结尾 NUL(2 字节)，三者都必须在负载内。
        if (cur > size || size - cur < bytes) return false;
        if (size - cur - bytes < sizeof(wchar_t)) return false;
        out.resize(chars);
        if (chars > 0) std::memcpy(out.data(), data + cur, bytes);
        cur += bytes + sizeof(wchar_t);
        return true;
    }

    bool skipString() {
        std::wstring tmp;
        return str(tmp);
    }
};

void splitFullPath(const std::wstring& fullPath, std::wstring& outPath, std::wstring& outFileName) {
    const size_t pos = fullPath.find_last_of(L"\\/");
    if (pos == std::wstring::npos) {
        outPath.clear();
        outFileName = fullPath;
        return;
    }
    outFileName = fullPath.substr(pos + 1);
    if (pos == 2 && fullPath[1] == L':') {
        // 盘根目录：路径保留 "C:\"；若 fullPath 就是 "C:\"，文件名回填盘符 "C:"。
        outPath = fullPath.substr(0, 3);
        if (outFileName.empty() && fullPath.size() == 3) outFileName = fullPath.substr(0, 2);
    } else {
        outPath = fullPath.substr(0, pos);
    }
}

std::wstring extensionWithoutDot(const std::wstring& fileName, bool isDirectory) {
    if (isDirectory || fileName.empty()) return {};
    const size_t dot = fileName.rfind(L'.');
    if (dot == std::wstring::npos || dot == 0 || dot + 1 >= fileName.size()) return {};
    return fileName.substr(dot + 1);
}

uint64_t normalizeFileTime(uint64_t v) { return v == kUnknownFileTime ? 0 : v; }

}  // namespace

bool findEverythingWindow(EverythingWindowInfo& out) {
    out = EverythingWindowInfo{};
    EnumEverythingCtx ctx{};
    ctx.out = &out;
    ctx.selfPid = GetCurrentProcessId();
    EnumWindows(enumEverythingProc, reinterpret_cast<LPARAM>(&ctx));
    return out.hwnd != nullptr;
}

bool sendQueryRaw(const IpcQueryRequest& req, std::vector<uint8_t>& rawOut, DWORD& win32Error,
                  EverythingWindowInfo* infoOut) {
    rawOut.clear();
    win32Error = 0;

    EverythingWindowInfo info;
    if (!findEverythingWindow(info)) {
        win32Error = ERROR_FILE_NOT_FOUND;
        return false;
    }
    if (infoOut) *infoOut = info;

    ReplyContext ctx;
    ctx.expectDwData = static_cast<ULONG_PTR>(kReplyCopyDataMessage);
    HWND replyHwnd = createReplyWindow(&ctx);
    if (!replyHwnd) {
        win32Error = GetLastError() ? GetLastError() : ERROR_GEN_FAILURE;
        return false;
    }

    // 构造 QUERY2W 负载：28 字节头 + 含结尾 NUL 的 UTF-16 搜索串。
    const size_t searchBytes = req.search.size() * sizeof(wchar_t);
    std::vector<uint8_t> payload(sizeof(RawQuery2Header) + searchBytes + sizeof(wchar_t), 0);
    RawQuery2Header hdr{};
    hdr.replyHwnd = static_cast<uint32_t>(reinterpret_cast<uintptr_t>(replyHwnd));
    hdr.replyCopyDataMessage = kReplyCopyDataMessage;
    hdr.searchFlags = req.searchFlags;
    hdr.offset = req.offset;
    hdr.maxResults = req.maxResults;
    hdr.requestFlags = req.requestFlags;
    hdr.sortType = req.sortType;
    std::memcpy(payload.data(), &hdr, sizeof(hdr));
    if (searchBytes > 0) {
        std::memcpy(payload.data() + sizeof(hdr), req.search.data(), searchBytes);
    }
    // 结尾 NUL 已由 vector 的零初始化保证。

    COPYDATASTRUCT cds{};
    cds.dwData = kCopyDataQuery2W;
    cds.cbData = static_cast<DWORD>(payload.size());
    cds.lpData = payload.data();

    const UINT timeoutMs = req.timeoutMs == 0 ? kDefaultTimeoutMs : req.timeoutMs;
    const ULONGLONG deadline = GetTickCount64() + timeoutMs;
    DWORD_PTR sendResult = 0;
    const LRESULT sent = SendMessageTimeoutW(
        info.hwnd, WM_COPYDATA, reinterpret_cast<WPARAM>(replyHwnd),
        reinterpret_cast<LPARAM>(&cds), SMTO_ABORTIFHUNG | SMTO_NORMAL, timeoutMs, &sendResult);
    const DWORD sendErr = sent ? 0 : GetLastError();

    if (!ctx.received) pumpUntilReply(ctx, deadline);

    DestroyWindow(replyHwnd);

    if (!ctx.received) {
        win32Error = sendErr != 0 ? sendErr : ERROR_TIMEOUT;
        T3_EV_LOG_WARN("EverythingIpc: query timed out (hwnd={}, sent={}, err={})",
                       static_cast<unsigned long long>(reinterpret_cast<uintptr_t>(info.hwnd)),
                       static_cast<int>(sent != 0), static_cast<unsigned long>(win32Error));
        return false;
    }
    rawOut = std::move(ctx.payload);
    return true;
}

bool probeRaw(IpcStatus& out, uint32_t timeoutMs, EverythingWindowInfo* infoOut) {
    out = IpcStatus{};
    EverythingWindowInfo info;
    if (!findEverythingWindow(info)) {
        out.error = L"未找到归属 Everything.exe 的 EVERYTHING_TASKBAR_NOTIFICATION 窗口";
        return false;
    }
    if (infoOut) *infoOut = info;

    const UINT wait = timeoutMs == 0 ? kDefaultTimeoutMs : timeoutMs;
    auto ask = [&](WPARAM cmd, LRESULT& value) -> bool {
        DWORD_PTR result = 0;
        const LRESULT sent = SendMessageTimeoutW(info.hwnd, WM_USER, cmd, 0,
                                                 SMTO_ABORTIFHUNG | SMTO_NORMAL, wait, &result);
        if (!sent) return false;
        value = static_cast<LRESULT>(result);
        return true;
    };

    LRESULT major = 0, minor = 0, revision = 0, build = 0, loaded = 0, busy = 0, admin = 0;
    const bool okMajor = ask(kProbeMajorVersion, major);
    if (!okMajor) {
        out.error = L"Everything 窗口未响应 WM_USER 探测";
        return false;
    }
    ask(kProbeMinorVersion, minor);
    ask(kProbeRevision, revision);
    ask(kProbeBuildNumber, build);
    ask(kProbeIsDbLoaded, loaded);
    ask(kProbeIsDbBusy, busy);
    ask(kProbeIsAdmin, admin);

    out.reachable = true;
    out.majorVersion = static_cast<uint32_t>(major);
    out.minorVersion = static_cast<uint32_t>(minor);
    out.revision = static_cast<uint32_t>(revision);
    out.buildNumber = static_cast<uint32_t>(build);
    out.dbLoaded = loaded != 0;
    out.dbBusy = busy != 0;
    out.isAdmin = admin != 0;
    return true;
}

bool parseList2(const uint8_t* data, size_t size, IpcQueryResult& out) {
    out.items.clear();
    out.ok = false;
    if (!data || size < sizeof(RawList2Header)) return false;

    RawList2Header hdr{};
    std::memcpy(&hdr, data, sizeof(hdr));
    out.totalItems = hdr.totitems;
    out.numItems = hdr.numitems;
    out.offset = hdr.offset;

    const size_t tableBytes = static_cast<size_t>(hdr.numitems) * sizeof(RawItem2);
    if (size - sizeof(RawList2Header) < tableBytes) return false;  // 条目表越界

    // 字段布局以回复头回显的 requestFlags 为准：Everything 若回显与请求不同，
    // 跟随回复才能正确解析，也不会把偏移算错。
    const uint32_t rf = hdr.requestFlags;

    std::vector<IpcItem> items;
    items.reserve(hdr.numitems);
    for (uint32_t i = 0; i < hdr.numitems; ++i) {
        RawItem2 raw{};
        std::memcpy(&raw, data + sizeof(RawList2Header) + static_cast<size_t>(i) * sizeof(raw),
                    sizeof(raw));
        if (raw.dataOffset >= size) return false;

        List2Reader rd{data, size, raw.dataOffset};
        IpcItem item;
        item.isDirectory = (raw.flags & kItemFlagFolder) != 0;

        bool haveName = false, havePath = false, haveFull = false, haveExt = false;
        if (rf & kReqFileName) { if (!rd.str(item.fileName)) return false; haveName = true; }
        if (rf & kReqPath) { if (!rd.str(item.path)) return false; havePath = true; }
        if (rf & kReqFullPathAndFileName) { if (!rd.str(item.fullPath)) return false; haveFull = true; }
        if (rf & kReqExtension) { if (!rd.str(item.extension)) return false; haveExt = true; }
        if (rf & kReqSize) { if (!rd.u64(item.fileSize)) return false; }
        if (rf & kReqDateCreated) { if (!rd.u64(item.dateCreated)) return false; }
        if (rf & kReqDateModified) { if (!rd.u64(item.dateModified)) return false; }
        if (rf & kReqDateAccessed) { if (!rd.u64(item.dateAccessed)) return false; }
        if (rf & kReqAttributes) { if (!rd.u32(item.attributes)) return false; }
        if (rf & kReqFileListFileName) { if (!rd.skipString()) return false; }
        if (rf & kReqRunCount) { uint32_t runCount = 0; if (!rd.u32(runCount)) return false; }
        if (rf & kReqDateRun) { uint64_t dateRun = 0; if (!rd.u64(dateRun)) return false; }
        if (rf & kReqDateRecentlyChanged) { uint64_t recent = 0; if (!rd.u64(recent)) return false; }
        if (rf & kReqHighlightedFileName) { if (!rd.skipString()) return false; }
        if (rf & kReqHighlightedPath) { if (!rd.skipString()) return false; }
        if (rf & kReqHighlightedFullPath) { if (!rd.skipString()) return false; }

        // 归一化：Everything 用 ~0 表示未知日期/大小，统一归零，避免上层把它当成有效值。
        item.dateCreated = normalizeFileTime(item.dateCreated);
        item.dateModified = normalizeFileTime(item.dateModified);
        item.dateAccessed = normalizeFileTime(item.dateAccessed);
        if (item.fileSize == kUnknownFileTime) item.fileSize = 0;

        if (!haveFull && havePath && haveName) {
            item.fullPath = (!item.path.empty() && item.path.back() == L'\\')
                                ? item.path + item.fileName
                                : item.path + L"\\" + item.fileName;
        }
        if ((!haveName || !havePath) && !item.fullPath.empty()) {
            std::wstring path, name;
            splitFullPath(item.fullPath, path, name);
            if (!haveName) item.fileName = name;
            if (!havePath) item.path = path;
        }
        if (!haveExt) item.extension = extensionWithoutDot(item.fileName, item.isDirectory);

        items.push_back(std::move(item));
    }

    out.items = std::move(items);
    out.numItems = static_cast<uint32_t>(out.items.size());
    out.ok = true;
    return true;
}

}  // namespace ipc

// .. EverythingGateway ..（纯直连：没有中继路径）

DWORD EverythingGateway::currentSessionId() {
    DWORD sessionId = 0;
    if (!ProcessIdToSessionId(GetCurrentProcessId(), &sessionId)) return 0;
    return sessionId;
}

EverythingGateway& EverythingGateway::instance() {
    static EverythingGateway inst;
    return inst;
}

IpcStatus EverythingGateway::probe() {
    IpcStatus status;
    ipc::probeRaw(status, kDefaultTimeoutMs);
    return status;
}

IpcQueryResult EverythingGateway::query(const IpcQueryRequest& req) {
    IpcQueryResult result;
    std::vector<uint8_t> raw;
    DWORD win32Error = 0;
    if (!ipc::sendQueryRaw(req, raw, win32Error)) {
        result.ok = false;
        result.win32Error = win32Error != 0 ? win32Error : ERROR_TIMEOUT;
        return result;
    }
    IpcQueryResult parsed;
    if (!ipc::parseList2(raw.data(), raw.size(), parsed)) {
        result.ok = false;
        result.win32Error = ERROR_BAD_FORMAT;
        return result;
    }
    return parsed;
}

}  // namespace tools3000::service::everything
