// ─────────────────────────────────────────────────────────────────────────────
// EverythingIpcBridge.cpp — Everything 1.4 兼容 IPC 协议桥接实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "search/EverythingIpcBridge.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cstring>
#include <cwctype>

namespace tools3000::search {
namespace {

#pragma pack(push, 1)
struct RawQuery1Header {
    uint32_t replyHwnd;
    uint32_t replyCopyDataMessage;
    uint32_t searchFlags;
    uint32_t offset;
    uint32_t maxResults;
};

struct RawQuery2Header {
    uint32_t replyHwnd;
    uint32_t replyCopyDataMessage;
    uint32_t searchFlags;
    uint32_t offset;
    uint32_t maxResults;
    uint32_t requestFlags;
    uint32_t sortType;
};

struct RawList1Header {
    uint32_t totfolders;
    uint32_t totfiles;
    uint32_t totitems;
    uint32_t numfolders;
    uint32_t numfiles;
    uint32_t numitems;
    uint32_t offset;
};

struct RawItem1 {
    uint32_t flags;
    uint32_t filenameOffset;
    uint32_t pathOffset;
};

struct RawList2Header {
    uint32_t totitems;
    uint32_t numitems;
    uint32_t offset;
    uint32_t requestFlags;
    uint32_t sortType;
};

struct RawItem2 {
    uint32_t flags;
    uint32_t dataOffset;
};
#pragma pack(pop)

static_assert(sizeof(RawQuery1Header) == 20, "EVERYTHING_IPC_QUERYW header must be 20 bytes");
static_assert(sizeof(RawQuery2Header) == 28, "EVERYTHING_IPC_QUERY2 header must be 28 bytes");
static_assert(sizeof(RawList1Header) == 28, "EVERYTHING_IPC_LISTW header must be 28 bytes");
static_assert(sizeof(RawItem1) == 12, "EVERYTHING_IPC_ITEMW must be 12 bytes");
static_assert(sizeof(RawList2Header) == 20, "EVERYTHING_IPC_LIST2 header must be 20 bytes");
static_assert(sizeof(RawItem2) == 8, "EVERYTHING_IPC_ITEM2 must be 8 bytes");

std::wstring ansiToWide(const char* src, size_t maxBytes) {
    if (!src || maxBytes == 0) return {};
    size_t len = 0;
    while (len < maxBytes && src[len] != '\0') ++len;
    if (len == 0) return {};
    int needed = MultiByteToWideChar(CP_ACP, 0, src, static_cast<int>(len), nullptr, 0);
    if (needed <= 0) return {};
    std::wstring out(static_cast<size_t>(needed), L'\0');
    MultiByteToWideChar(CP_ACP, 0, src, static_cast<int>(len), out.data(), needed);
    return out;
}

std::string wideToAnsi(const std::wstring& src) {
    if (src.empty()) return {};
    int needed = WideCharToMultiByte(CP_ACP, 0, src.c_str(), static_cast<int>(src.size()),
                                     nullptr, 0, nullptr, nullptr);
    if (needed <= 0) return {};
    std::string out(static_cast<size_t>(needed), '\0');
    WideCharToMultiByte(CP_ACP, 0, src.c_str(), static_cast<int>(src.size()),
                        out.data(), needed, nullptr, nullptr);
    return out;
}

void appendBytes(std::vector<uint8_t>& buf, const void* data, size_t len) {
    const auto* p = static_cast<const uint8_t*>(data);
    buf.insert(buf.end(), p, p + len);
}

void appendU32(std::vector<uint8_t>& buf, uint32_t v) {
    appendBytes(buf, &v, sizeof(v));
}

void appendU64(std::vector<uint8_t>& buf, uint64_t v) {
    appendBytes(buf, &v, sizeof(v));
}

void appendWideStringNul(std::vector<uint8_t>& buf, const std::wstring& s) {
    if (!s.empty()) {
        appendBytes(buf, s.data(), s.size() * sizeof(wchar_t));
    }
    const wchar_t nul = L'\0';
    appendBytes(buf, &nul, sizeof(nul));
}

void appendAnsiStringNul(std::vector<uint8_t>& buf, const std::wstring& s) {
    const std::string a = wideToAnsi(s);
    if (!a.empty()) {
        appendBytes(buf, a.data(), a.size());
    }
    buf.push_back(0u);
}

void appendCountedString(std::vector<uint8_t>& buf, const std::wstring& s, bool unicode) {
    if (unicode) {
        appendU32(buf, static_cast<uint32_t>(s.size()));
        appendWideStringNul(buf, s);
    } else {
        const std::string a = wideToAnsi(s);
        appendU32(buf, static_cast<uint32_t>(a.size()));
        if (!a.empty()) appendBytes(buf, a.data(), a.size());
        buf.push_back(0u);
    }
}

std::wstring extractExtensionWithoutDot(const std::wstring& fileName, bool isDirectory) {
    if (isDirectory || fileName.empty()) return {};
    const size_t dot = fileName.rfind(L'.');
    if (dot == std::wstring::npos || dot == 0 || dot + 1 >= fileName.size()) return {};
    return fileName.substr(dot + 1);
}

int compareNoCase(const std::wstring& a, const std::wstring& b) noexcept {
    const size_t n = (std::min)(a.size(), b.size());
    for (size_t i = 0; i < n; ++i) {
        const wint_t ca = std::towlower(a[i]);
        const wint_t cb = std::towlower(b[i]);
        if (ca != cb) return ca < cb ? -1 : 1;
    }
    if (a.size() != b.size()) return a.size() < b.size() ? -1 : 1;
    return 0;
}

struct EnumOtherEverythingCtx {
    const wchar_t* targetClass = nullptr;
    DWORD selfPid = 0;
    bool foundExternal = false;
};

BOOL CALLBACK enumOtherEverythingProc(HWND hwnd, LPARAM lParam) {
    auto* ctx = reinterpret_cast<EnumOtherEverythingCtx*>(lParam);
    if (!ctx || !ctx->targetClass) return FALSE;
    wchar_t cls[128]{};
    if (GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls))) <= 0) {
        return TRUE;
    }
    if (_wcsicmp(cls, ctx->targetClass) == 0) {
        DWORD pid = 0;
        GetWindowThreadProcessId(hwnd, &pid);
        if (pid != 0 && pid != ctx->selfPid) {
            ctx->foundExternal = true;
            return FALSE;
        }
    }
    return TRUE;
}

} // namespace

EverythingIpcBridge& EverythingIpcBridge::instance() {
    static EverythingIpcBridge inst;
    return inst;
}

EverythingIpcBridge::EverythingIpcBridge() = default;

EverythingIpcBridge::~EverythingIpcBridge() {
    stop();
}

bool EverythingIpcBridge::isExternalEverythingRunning(const wchar_t* windowClass) {
    EnumOtherEverythingCtx ctx{};
    ctx.targetClass = (windowClass && *windowClass) ? windowClass : EverythingIpcConstants::kWindowClassName;
    ctx.selfPid = GetCurrentProcessId();
    EnumWindows(enumOtherEverythingProc, reinterpret_cast<LPARAM>(&ctx));
    return ctx.foundExternal;
}

EverythingIpcStatus EverythingIpcBridge::status() const noexcept {
    EverythingIpcStatus st{};
    st.enabled = m_enabled.load(std::memory_order_acquire);
    st.active = m_active.load(std::memory_order_acquire);
    st.conflictWithNativeEverything = m_conflictWithNative.load(std::memory_order_acquire);
    st.handledQueries = m_handledQueries.load(std::memory_order_acquire);
    return st;
}

bool EverythingIpcBridge::start(QueryHandler queryHandler,
                                AdminProbeHandler adminProbe,
                                const wchar_t* customWindowClassForTest) {
    std::lock_guard<std::mutex> lock(m_ctrlMutex);
    const std::wstring className = (customWindowClassForTest && *customWindowClassForTest)
        ? std::wstring(customWindowClassForTest)
        : std::wstring(EverythingIpcConstants::kWindowClassName);

    m_enabled.store(true, std::memory_order_release);

    if (m_active.load(std::memory_order_acquire) && m_hwnd.load(std::memory_order_acquire)) {
        std::lock_guard<std::mutex> hlock(m_handlerMutex);
        m_queryHandler = std::move(queryHandler);
        m_adminProbe = std::move(adminProbe);
        return true;
    }

    // 启动前检测原生 Everything：若已存在非本进程窗口则礼貌避让，零抢占冲突
    if (isExternalEverythingRunning(className.c_str())) {
        m_conflictWithNative.store(true, std::memory_order_release);
        m_active.store(false, std::memory_order_release);
        LOG_INFO("EverythingIpcBridge: native Everything instance detected, yielding gracefully");
        return false;
    }
    m_conflictWithNative.store(false, std::memory_order_release);

    {
        std::lock_guard<std::mutex> hlock(m_handlerMutex);
        m_queryHandler = std::move(queryHandler);
        m_adminProbe = std::move(adminProbe);
    }

    if (m_thread.joinable()) {
        m_thread.join();
    }
    m_initSucceeded = false;
    m_readyEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!m_readyEvent) return false;

    m_thread = std::thread(&EverythingIpcBridge::messageLoopThread, this, className);
    WaitForSingleObject(m_readyEvent, 3000);
    CloseHandle(m_readyEvent);
    m_readyEvent = nullptr;

    if (!m_initSucceeded) {
        if (m_thread.joinable()) m_thread.join();
        return false;
    }
    return true;
}

void EverythingIpcBridge::stop() {
    std::lock_guard<std::mutex> lock(m_ctrlMutex);
    m_enabled.store(false, std::memory_order_release);
    m_conflictWithNative.store(false, std::memory_order_release);

    const HWND h = m_hwnd.load(std::memory_order_acquire);
    const DWORD tid = m_threadId.load(std::memory_order_acquire);
    if (h && IsWindow(h)) {
        PostMessageW(h, WM_CLOSE, 0, 0);
    } else if (tid != 0) {
        PostThreadMessageW(tid, WM_QUIT, 0, 0);
    }
    if (m_thread.joinable()) {
        m_thread.join();
    }
    m_hwnd.store(nullptr, std::memory_order_release);
    m_threadId.store(0, std::memory_order_release);
    m_active.store(false, std::memory_order_release);
    {
        std::lock_guard<std::mutex> hlock(m_handlerMutex);
        m_queryHandler = {};
        m_adminProbe = {};
    }
}

void EverythingIpcBridge::messageLoopThread(std::wstring windowClassName) {
    m_threadId.store(GetCurrentThreadId(), std::memory_order_release);
    HMODULE hMod = nullptr;
    if (!GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            reinterpret_cast<LPCWSTR>(&EverythingIpcBridge::staticWndProc), &hMod) || !hMod) {
        hMod = GetModuleHandleW(nullptr);
    }

    WNDCLASSEXW wc{sizeof(wc)};
    wc.lpfnWndProc = staticWndProc;
    wc.hInstance = hMod;
    wc.lpszClassName = windowClassName.c_str();
    if (!RegisterClassExW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) {
        LOG_WARN("EverythingIpcBridge: RegisterClassExW failed, error={}", GetLastError());
        if (m_readyEvent) SetEvent(m_readyEvent);
        return;
    }

    // 必须创建顶层不可见 WS_POPUP 窗口（FindWindowW 无法枚举 HWND_MESSAGE 窗口）
    HWND hwnd = CreateWindowExW(
        0, windowClassName.c_str(), EverythingIpcConstants::kWindowTitle,
        WS_POPUP, 0, 0, 0, 0, nullptr, nullptr, hMod, this);
    if (!hwnd) {
        LOG_WARN("EverythingIpcBridge: CreateWindowExW failed, error={}", GetLastError());
        if (m_readyEvent) SetEvent(m_readyEvent);
        return;
    }

    // 显式穿透 UIPI，保障不同权限级别客户端 (如标准用户 Directory Opus <-> 提权 Tools3000) 正常通信
    ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, nullptr);
    ChangeWindowMessageFilterEx(hwnd, WM_USER, MSGFLT_ALLOW, nullptr);

    m_hwnd.store(hwnd, std::memory_order_release);
    m_active.store(true, std::memory_order_release);
    m_initSucceeded = true;
    LOG_INFO("EverythingIpcBridge: compatibility window active (DEMAND_START preserved)");
    if (m_readyEvent) SetEvent(m_readyEvent);

    MSG msg{};
    while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    m_active.store(false, std::memory_order_release);
    m_hwnd.store(nullptr, std::memory_order_release);
    UnregisterClassW(windowClassName.c_str(), hMod);
}

LRESULT CALLBACK EverythingIpcBridge::staticWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto* self = reinterpret_cast<EverythingIpcBridge*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (msg == WM_NCCREATE) {
        const auto* cs = reinterpret_cast<CREATESTRUCTW*>(lParam);
        self = static_cast<EverythingIpcBridge*>(cs->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    }
    if (!self) return DefWindowProcW(hwnd, msg, wParam, lParam);
    return self->handleMessage(hwnd, msg, wParam, lParam);
}

LRESULT EverythingIpcBridge::handleMessage(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    switch (msg) {
        case WM_USER: {
            using namespace EverythingIpcConstants;
            switch (wParam) {
                case kCmdGetMajorVersion: return kCompatMajorVersion;
                case kCmdGetMinorVersion: return kCompatMinorVersion;
                case kCmdGetRevision: return kCompatRevision;
                case kCmdGetBuildNumber: return kCompatBuildNumber;
                case kCmdGetTargetMachine:
#if defined(_M_ARM64)
                    return 4; // EVERYTHING_IPC_TARGET_MACHINE_ARM64
#elif defined(_M_X64)
                    return 2; // EVERYTHING_IPC_TARGET_MACHINE_X64
#else
                    return 1; // EVERYTHING_IPC_TARGET_MACHINE_X86
#endif
                case kCmdIsDbLoaded:
                    // 严守 DEMAND_START：健康检查汇报就绪，绝不借机提前唤醒 Tools3000_SearchService
                    return 1;
                case kCmdIsDbBusy:
                    return 0;
                case kCmdIsAdmin: {
                    AdminProbeHandler probe;
                    {
                        std::lock_guard<std::mutex> lock(m_handlerMutex);
                        probe = m_adminProbe;
                    }
                    return (probe && probe()) ? 1 : 0;
                }
                case kCmdIsAppData:
                    return 1;
                default:
                    return 0;
            }
        }
        case WM_COPYDATA:
            return handleCopyData(hwnd, reinterpret_cast<const COPYDATASTRUCT*>(lParam));
        case WM_CLOSE:
            DestroyWindow(hwnd);
            return 0;
        case WM_DESTROY:
            PostQuitMessage(0);
            return 0;
        default:
            return DefWindowProcW(hwnd, msg, wParam, lParam);
    }
}

LRESULT EverythingIpcBridge::handleCopyData(HWND hwnd, const COPYDATASTRUCT* cds) {
    if (!cds) return FALSE;
    EverythingIpcQuery query{};
    if (!parseCopyDataQuery(*cds, query)) {
        return FALSE;
    }

    QueryHandler handler;
    {
        std::lock_guard<std::mutex> lock(m_handlerMutex);
        handler = m_queryHandler;
    }
    if (!handler) return FALSE;

    EverythingIpcQueryReply reply = handler(query);
    sortResultItems(reply.items, query.sortType);

    // 应用 offset / maxResults 分页切片
    const uint32_t totalAll = reply.totalItems > 0
        ? reply.totalItems
        : static_cast<uint32_t>(reply.items.size());
    uint32_t totFolders = reply.totalFolders;
    uint32_t totFiles = reply.totalFiles;
    if (totFolders == 0 && totFiles == 0 && !reply.items.empty()) {
        for (const auto& it : reply.items) {
            if (it.isDirectory) ++totFolders;
            else ++totFiles;
        }
    }
    reply.totalItems = totalAll;
    reply.totalFolders = totFolders;
    reply.totalFiles = totFiles;

    if (query.offset >= reply.items.size()) {
        reply.items.clear();
    } else {
        if (query.offset > 0) {
            reply.items.erase(reply.items.begin(), reply.items.begin() + query.offset);
        }
        const size_t limit = (query.maxResults == 0 || query.maxResults == 0xFFFFFFFFu)
            ? EverythingIpcConstants::kMaxSafeResultsPerQuery
            : (std::min)(static_cast<size_t>(query.maxResults),
                         static_cast<size_t>(EverythingIpcConstants::kMaxSafeResultsPerQuery));
        if (reply.items.size() > limit) {
            reply.items.resize(limit);
        }
    }

    std::vector<uint8_t> payload = query.isVersion2
        ? serializeList2Response(query, reply)
        : serializeList1Response(query, reply);

    const HWND targetHwnd = reinterpret_cast<HWND>(
        static_cast<uintptr_t>(static_cast<intptr_t>(static_cast<int32_t>(query.replyHwndRaw))));
    if (!targetHwnd || !IsWindow(targetHwnd)) {
        return FALSE;
    }

    COPYDATASTRUCT replyCds{};
    replyCds.dwData = static_cast<ULONG_PTR>(query.replyCopyDataMessage);
    replyCds.cbData = static_cast<DWORD>(payload.size());
    replyCds.lpData = payload.empty() ? nullptr : payload.data();

    DWORD_PTR sendResult = 0;
    const LRESULT sent = SendMessageTimeoutW(
        targetHwnd, WM_COPYDATA,
        reinterpret_cast<WPARAM>(hwnd),
        reinterpret_cast<LPARAM>(&replyCds),
        SMTO_ABORTIFHUNG | SMTO_NORMAL,
        EverythingIpcConstants::kReplyTimeoutMs,
        &sendResult);
    m_handledQueries.fetch_add(1, std::memory_order_relaxed);
    return sent != 0 ? TRUE : FALSE;
}

bool EverythingIpcBridge::parseCopyDataQuery(const COPYDATASTRUCT& cds, EverythingIpcQuery& outQuery) {
    using namespace EverythingIpcConstants;
    if (!cds.lpData || cds.cbData == 0) return false;
    const auto* bytes = static_cast<const uint8_t*>(cds.lpData);

    if (cds.dwData == kCopyDataQueryW || cds.dwData == kCopyDataQueryA) {
        if (cds.cbData < sizeof(RawQuery1Header)) return false;
        RawQuery1Header hdr{};
        std::memcpy(&hdr, bytes, sizeof(hdr));
        outQuery.isVersion2 = false;
        outQuery.isUnicode = (cds.dwData == kCopyDataQueryW);
        outQuery.replyHwndRaw = hdr.replyHwnd;
        outQuery.replyCopyDataMessage = hdr.replyCopyDataMessage;
        outQuery.searchFlags = hdr.searchFlags;
        outQuery.offset = hdr.offset;
        outQuery.maxResults = hdr.maxResults;
        outQuery.requestFlags = kReqFileName | kReqPath;
        outQuery.sortType = kSortNameAsc;

        const size_t strBytes = cds.cbData - sizeof(RawQuery1Header);
        if (outQuery.isUnicode) {
            const size_t maxChars = strBytes / sizeof(wchar_t);
            const auto* wstr = reinterpret_cast<const wchar_t*>(bytes + sizeof(RawQuery1Header));
            size_t len = 0;
            while (len < maxChars && wstr[len] != L'\0') ++len;
            outQuery.searchString.assign(wstr, len);
        } else {
            outQuery.searchString = ansiToWide(
                reinterpret_cast<const char*>(bytes + sizeof(RawQuery1Header)), strBytes);
        }
        return true;
    }

    if (cds.dwData == kCopyDataQuery2W || cds.dwData == kCopyDataQuery2A) {
        if (cds.cbData < sizeof(RawQuery2Header)) return false;
        RawQuery2Header hdr{};
        std::memcpy(&hdr, bytes, sizeof(hdr));
        outQuery.isVersion2 = true;
        outQuery.isUnicode = (cds.dwData == kCopyDataQuery2W);
        outQuery.replyHwndRaw = hdr.replyHwnd;
        outQuery.replyCopyDataMessage = hdr.replyCopyDataMessage;
        outQuery.searchFlags = hdr.searchFlags;
        outQuery.offset = hdr.offset;
        outQuery.maxResults = hdr.maxResults;
        outQuery.requestFlags = hdr.requestFlags;
        outQuery.sortType = hdr.sortType;

        const size_t strBytes = cds.cbData - sizeof(RawQuery2Header);
        if (outQuery.isUnicode) {
            const size_t maxChars = strBytes / sizeof(wchar_t);
            const auto* wstr = reinterpret_cast<const wchar_t*>(bytes + sizeof(RawQuery2Header));
            size_t len = 0;
            while (len < maxChars && wstr[len] != L'\0') ++len;
            outQuery.searchString.assign(wstr, len);
        } else {
            outQuery.searchString = ansiToWide(
                reinterpret_cast<const char*>(bytes + sizeof(RawQuery2Header)), strBytes);
        }
        return true;
    }

    return false;
}

void EverythingIpcBridge::splitFullPath(const std::wstring& fullPath,
                                        std::wstring& outPath,
                                        std::wstring& outFileName) {
    const size_t pos = fullPath.find_last_of(L"\\/");
    if (pos == std::wstring::npos) {
        outPath.clear();
        outFileName = fullPath;
        return;
    }
    outFileName = fullPath.substr(pos + 1);
    if (pos == 2 && fullPath[1] == L':') {
        outPath = fullPath.substr(0, 3); // 根盘符保留 "C:\"
    } else {
        outPath = fullPath.substr(0, pos);
    }
}

void EverythingIpcBridge::sortResultItems(std::vector<EverythingIpcResultItem>& items, uint32_t sortType) {
    using namespace EverythingIpcConstants;
    if (items.size() <= 1) return;
    std::stable_sort(items.begin(), items.end(), [sortType](const EverythingIpcResultItem& a,
                                                            const EverythingIpcResultItem& b) {
        switch (sortType) {
            case kSortNameDesc:
                return compareNoCase(a.fileName, b.fileName) > 0;
            case kSortPathAsc: {
                const int cmp = compareNoCase(a.path, b.path);
                return cmp != 0 ? (cmp < 0) : (compareNoCase(a.fileName, b.fileName) < 0);
            }
            case kSortPathDesc: {
                const int cmp = compareNoCase(a.path, b.path);
                return cmp != 0 ? (cmp > 0) : (compareNoCase(a.fileName, b.fileName) > 0);
            }
            case kSortSizeAsc:
                return a.fileSize < b.fileSize;
            case kSortSizeDesc:
                return a.fileSize > b.fileSize;
            case kSortExtensionAsc:
                return compareNoCase(extractExtensionWithoutDot(a.fileName, a.isDirectory),
                                     extractExtensionWithoutDot(b.fileName, b.isDirectory)) < 0;
            case kSortExtensionDesc:
                return compareNoCase(extractExtensionWithoutDot(a.fileName, a.isDirectory),
                                     extractExtensionWithoutDot(b.fileName, b.isDirectory)) > 0;
            case kSortDateCreatedAsc:
                return a.dateCreated < b.dateCreated;
            case kSortDateCreatedDesc:
                return a.dateCreated > b.dateCreated;
            case kSortDateModifiedAsc:
                return a.dateModified < b.dateModified;
            case kSortDateModifiedDesc:
                return a.dateModified > b.dateModified;
            case kSortNameAsc:
            default:
                if (a.isDirectory != b.isDirectory) return a.isDirectory && !b.isDirectory;
                return compareNoCase(a.fileName, b.fileName) < 0;
        }
    });
}

std::vector<uint8_t> EverythingIpcBridge::serializeList1Response(const EverythingIpcQuery& query,
                                                                 const EverythingIpcQueryReply& reply) {
    using namespace EverythingIpcConstants;
    const uint32_t numItems = static_cast<uint32_t>(reply.items.size());
    uint32_t numFolders = 0;
    uint32_t numFiles = 0;
    for (const auto& item : reply.items) {
        if (item.isDirectory) ++numFolders;
        else ++numFiles;
    }

    RawList1Header hdr{};
    hdr.totfolders = reply.totalFolders;
    hdr.totfiles = reply.totalFiles;
    hdr.totitems = reply.totalItems;
    hdr.numfolders = numFolders;
    hdr.numfiles = numFiles;
    hdr.numitems = numItems;
    hdr.offset = query.offset;

    const size_t tableEnd = sizeof(RawList1Header) + static_cast<size_t>(numItems) * sizeof(RawItem1);
    std::vector<uint8_t> buf;
    buf.reserve(tableEnd + static_cast<size_t>(numItems) * 96u);
    buf.resize(tableEnd, 0u);
    std::memcpy(buf.data(), &hdr, sizeof(hdr));

    for (uint32_t i = 0; i < numItems; ++i) {
        const auto& item = reply.items[i];
        std::wstring path = item.path;
        std::wstring name = item.fileName;
        if ((path.empty() || name.empty()) && !item.fullPath.empty()) {
            splitFullPath(item.fullPath, path, name);
        }

        RawItem1 raw{};
        raw.flags = item.isDirectory ? kItemFlagFolder : 0u;
        raw.filenameOffset = static_cast<uint32_t>(buf.size());
        if (query.isUnicode) appendWideStringNul(buf, name);
        else appendAnsiStringNul(buf, name);

        raw.pathOffset = static_cast<uint32_t>(buf.size());
        if (query.isUnicode) appendWideStringNul(buf, path);
        else appendAnsiStringNul(buf, path);

        std::memcpy(buf.data() + sizeof(RawList1Header) + static_cast<size_t>(i) * sizeof(RawItem1),
                    &raw, sizeof(raw));
    }
    return buf;
}

std::vector<uint8_t> EverythingIpcBridge::serializeList2Response(const EverythingIpcQuery& query,
                                                                 const EverythingIpcQueryReply& reply) {
    using namespace EverythingIpcConstants;
    const uint32_t numItems = static_cast<uint32_t>(reply.items.size());
    const uint32_t rf = query.requestFlags;

    RawList2Header hdr{};
    hdr.totitems = reply.totalItems;
    hdr.numitems = numItems;
    hdr.offset = query.offset;
    hdr.requestFlags = rf;
    hdr.sortType = query.sortType;

    const size_t tableEnd = sizeof(RawList2Header) + static_cast<size_t>(numItems) * sizeof(RawItem2);
    std::vector<uint8_t> buf;
    buf.reserve(tableEnd + static_cast<size_t>(numItems) * 128u);
    buf.resize(tableEnd, 0u);
    std::memcpy(buf.data(), &hdr, sizeof(hdr));

    for (uint32_t i = 0; i < numItems; ++i) {
        const auto& item = reply.items[i];
        std::wstring path = item.path;
        std::wstring name = item.fileName;
        std::wstring full = item.fullPath;
        if ((path.empty() || name.empty()) && !full.empty()) {
            splitFullPath(full, path, name);
        } else if (full.empty()) {
            if (!path.empty() && path.back() != L'\\') full = path + L"\\" + name;
            else full = path + name;
        }

        RawItem2 raw{};
        raw.flags = item.isDirectory ? kItemFlagFolder : 0u;
        raw.dataOffset = static_cast<uint32_t>(buf.size());

        // 严格按 Everything SDK request_flags 升序位序序列化，零偏移错位
        if (rf & kReqFileName) appendCountedString(buf, name, query.isUnicode);
        if (rf & kReqPath) appendCountedString(buf, path, query.isUnicode);
        if (rf & kReqFullPathAndFileName) appendCountedString(buf, full, query.isUnicode);
        if (rf & kReqExtension) {
            appendCountedString(buf, extractExtensionWithoutDot(name, item.isDirectory), query.isUnicode);
        }
        if (rf & kReqSize) {
            const uint64_t sizeVal = item.isDirectory ? static_cast<uint64_t>(-1LL) : item.fileSize;
            appendU64(buf, sizeVal);
        }
        if (rf & kReqDateCreated) appendU64(buf, item.dateCreated);
        if (rf & kReqDateModified) appendU64(buf, item.dateModified);
        if (rf & kReqDateAccessed) appendU64(buf, item.dateAccessed);
        if (rf & kReqAttributes) {
            const uint32_t attr = item.fileAttributes != 0
                ? item.fileAttributes
                : (item.isDirectory ? FILE_ATTRIBUTE_DIRECTORY : FILE_ATTRIBUTE_NORMAL);
            appendU32(buf, attr);
        }
        if (rf & kReqFileListFileName) appendCountedString(buf, L"", query.isUnicode);
        if (rf & kReqRunCount) appendU32(buf, 0u);
        if (rf & kReqDateRun) appendU64(buf, 0u);
        if (rf & kReqDateRecentlyChanged) appendU64(buf, item.dateModified);
        if (rf & kReqHighlightedFileName) appendCountedString(buf, name, query.isUnicode);
        if (rf & kReqHighlightedPath) appendCountedString(buf, path, query.isUnicode);
        if (rf & kReqHighlightedFullPath) appendCountedString(buf, full, query.isUnicode);

        std::memcpy(buf.data() + sizeof(RawList2Header) + static_cast<size_t>(i) * sizeof(RawItem2),
                    &raw, sizeof(raw));
    }
    return buf;
}

} // namespace tools3000::search
