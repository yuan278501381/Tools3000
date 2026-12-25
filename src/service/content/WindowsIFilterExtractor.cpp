#include "WindowsIFilterExtractor.h"
#include "ContentMatchUtils.h"
#include "ContentTextCache.h"
#include "OutOfProcessIFilterRunner.h"
#include "../SafeMappedRead.h"

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <ole2.h>
#include <filter.h>
#include <filterr.h>

#include <algorithm>
#include <atomic>
#include <cstring>
#include <cwctype>
#include <limits>
#include <memory>
#include <mutex>
#include <new>
#include <vector>

namespace tools3000::service::content {

namespace {

constexpr uint64_t MaxIFilterFileBytes = 100ULL * 1024ULL * 1024ULL;
constexpr size_t MaxBinaryFallbackScanBytes = 64ULL * 1024ULL * 1024ULL;
constexpr size_t MaxExtractedTotalChars = 15ULL * 1024ULL * 1024ULL;
constexpr ULONG IFilterChunkReadChars = 16384;
constexpr size_t CancelCheckByteStride = 16384;
constexpr ULONGLONG MaxIFilterExtractDurationMs = 900ULL;
constexpr DWORD kMsvcCppExceptionCode = 0xE06D7363u;

using PfnLoadIFilter = HRESULT (STDAPICALLTYPE*)(PCWSTR pwcsPath, IUnknown* pUnkOuter, void** ppIUnk);
using PfnBindIFilterFromStream = HRESULT (STDAPICALLTYPE*)(IStream* pStm, IUnknown* pUnkOuter, void** ppIUnk);

struct QueryDllFunctions {
    PfnLoadIFilter loadIFilter = nullptr;
    PfnBindIFilterFromStream bindIFilterFromStream = nullptr;
};

const QueryDllFunctions& resolveQueryDllFunctionsForWorkerOnly() noexcept {
    static std::once_flag s_once;
    static QueryDllFunctions s_fns{};
    if (!isInsideIFilterWorkerProcess()) {
        return s_fns;
    }
    try {
        std::call_once(s_once, []() {
            HMODULE hMod = LoadLibraryExW(L"query.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
            if (!hMod) {
                hMod = LoadLibraryW(L"query.dll");
            }
            if (hMod) {
                s_fns.loadIFilter = reinterpret_cast<PfnLoadIFilter>(GetProcAddress(hMod, "LoadIFilter"));
                s_fns.bindIFilterFromStream =
                    reinterpret_cast<PfnBindIFilterFromStream>(GetProcAddress(hMod, "BindIFilterFromStream"));
            }
        });
    } catch (...) {
    }
    return s_fns;
}

// 仅拦截硬件/系统 SEH 异常，严禁吞掉 MSVC C++ 异常 (0xE06D7363)，
// 否则会跳过 C++ 栈展开破坏 COM IFilter 内部锁与 RAII 状态。
LONG filterHardwareSehOnly(DWORD exceptionCode) noexcept {
    return (exceptionCode == kMsvcCppExceptionCode)
        ? EXCEPTION_CONTINUE_SEARCH
        : EXCEPTION_EXECUTE_HANDLER;
}

// ── 两层隔离 SEH 包装：内层纯 POD 只抓硬件故障，C++ 异常向上交由外层 try/catch 完成栈展开 ──
HRESULT rawSehBindIFilterFromStream(
    PfnBindIFilterFromStream fn,
    IStream* pStm,
    void** ppFilter
) {
    __try {
        return fn(pStm, nullptr, ppFilter);
    } __except (filterHardwareSehOnly(GetExceptionCode())) {
        *ppFilter = nullptr;
        return E_FAIL;
    }
}

HRESULT sehBindIFilterFromStream(
    PfnBindIFilterFromStream fn,
    IStream* pStm,
    void** ppFilter
) noexcept {
    if (!fn || !pStm || !ppFilter) return E_INVALIDARG;
    *ppFilter = nullptr;
    try {
        return rawSehBindIFilterFromStream(fn, pStm, ppFilter);
    } catch (...) {
        *ppFilter = nullptr;
        return E_FAIL;
    }
}

HRESULT rawSehLoadIFilterByPath(
    PfnLoadIFilter fn,
    PCWSTR path,
    void** ppFilter
) {
    __try {
        return fn(path, nullptr, ppFilter);
    } __except (filterHardwareSehOnly(GetExceptionCode())) {
        *ppFilter = nullptr;
        return E_FAIL;
    }
}

HRESULT sehLoadIFilterByPath(
    PfnLoadIFilter fn,
    PCWSTR path,
    void** ppFilter
) noexcept {
    if (!fn || !path || !ppFilter) return E_INVALIDARG;
    *ppFilter = nullptr;
    try {
        return rawSehLoadIFilterByPath(fn, path, ppFilter);
    } catch (...) {
        *ppFilter = nullptr;
        return E_FAIL;
    }
}

HRESULT rawSehIFilterInit(IFilter* pFilter, ULONG grfFlags, ULONG* pdwFlags) {
    __try {
        return pFilter->Init(grfFlags, 0, nullptr, pdwFlags);
    } __except (filterHardwareSehOnly(GetExceptionCode())) {
        return E_FAIL;
    }
}

HRESULT sehIFilterInit(IFilter* pFilter, ULONG grfFlags, ULONG* pdwFlags) noexcept {
    if (!pFilter || !pdwFlags) return E_INVALIDARG;
    try {
        return rawSehIFilterInit(pFilter, grfFlags, pdwFlags);
    } catch (...) {
        return E_FAIL;
    }
}

HRESULT rawSehIFilterGetChunk(IFilter* pFilter, STAT_CHUNK* pStat) {
    __try {
        return pFilter->GetChunk(pStat);
    } __except (filterHardwareSehOnly(GetExceptionCode())) {
        return E_FAIL;
    }
}

HRESULT sehIFilterGetChunk(IFilter* pFilter, STAT_CHUNK* pStat) noexcept {
    if (!pFilter || !pStat) return E_INVALIDARG;
    try {
        return rawSehIFilterGetChunk(pFilter, pStat);
    } catch (...) {
        return E_FAIL;
    }
}

HRESULT rawSehIFilterGetText(IFilter* pFilter, ULONG* pcwcBuffer, WCHAR* awcBuffer) {
    __try {
        return pFilter->GetText(pcwcBuffer, awcBuffer);
    } __except (filterHardwareSehOnly(GetExceptionCode())) {
        *pcwcBuffer = 0;
        return E_FAIL;
    }
}

HRESULT sehIFilterGetText(IFilter* pFilter, ULONG* pcwcBuffer, WCHAR* awcBuffer) noexcept {
    if (!pFilter || !pcwcBuffer || !awcBuffer) return E_INVALIDARG;
    try {
        return rawSehIFilterGetText(pFilter, pcwcBuffer, awcBuffer);
    } catch (...) {
        *pcwcBuffer = 0;
        return E_FAIL;
    }
}

void rawSehSafeReleaseUnknown(IUnknown* ptr) {
    __try {
        ptr->Release();
    } __except (filterHardwareSehOnly(GetExceptionCode())) {
    }
}

void sehSafeReleaseUnknown(IUnknown* ptr) noexcept {
    if (!ptr) return;
    try {
        rawSehSafeReleaseUnknown(ptr);
    } catch (...) {
    }
}

std::wstring extractLeafFileName(std::wstring_view path) {
    const size_t sep = path.find_last_of(L"\\/");
    if (sep == std::wstring_view::npos) {
        return std::wstring(path);
    }
    return std::wstring(path.substr(sep + 1));
}

std::wstring extractNormalizedLowerExt(std::wstring_view path) {
    const size_t sep = path.find_last_of(L"\\/");
    const std::wstring_view leaf = (sep == std::wstring_view::npos) ? path : path.substr(sep + 1);
    const size_t dotPos = leaf.rfind(L'.');
    if (dotPos == std::wstring_view::npos || dotPos + 1 >= leaf.size()) {
        return {};
    }
    return ContentFormatFilter::normalizeExt(leaf.substr(dotPos + 1));
}

bool isDeadlineExpired(ULONGLONG deadlineTick) noexcept {
    return deadlineTick != 0 && GetTickCount64() >= deadlineTick;
}

bool safeCheckCancelled(const CancellationCheck& isCancelled) noexcept {
    if (!isCancelled) return false;
    try {
        return isCancelled();
    } catch (...) {
        return true;
    }
}

// 共享取消令牌与生命周期所有权包装（杜绝裸栈指针 / 悬垂句柄 UAF）
struct SharedStreamCancelState {
    std::shared_ptr<std::atomic<bool>> cancelFlag;
    CancellationCheck callback;
    ULONGLONG deadlineTick = 0;

    [[nodiscard]] bool isAborted() const noexcept {
        if (cancelFlag && cancelFlag->load(std::memory_order_acquire)) {
            return true;
        }
        if (isDeadlineExpired(deadlineTick)) {
            return true;
        }
        if (callback) {
            try {
                if (callback()) {
                    if (cancelFlag) {
                        cancelFlag->store(true, std::memory_order_release);
                    }
                    return true;
                }
            } catch (...) {
                if (cancelFlag) {
                    cancelFlag->store(true, std::memory_order_release);
                }
                return true;
            }
        }
        return false;
    }
};

struct MappedMemoryOwner {
    HANDLE hMapping = nullptr;
    const uint8_t* mappedView = nullptr;
    size_t mappedSize = 0;
    std::vector<uint8_t> ownedBuffer;

    ~MappedMemoryOwner() noexcept {
        if (mappedView) {
            UnmapViewOfFile(mappedView);
            mappedView = nullptr;
        }
        if (hMapping && hMapping != INVALID_HANDLE_VALUE) {
            CloseHandle(hMapping);
            hMapping = nullptr;
        }
    }

    MappedMemoryOwner() = default;
    MappedMemoryOwner(const MappedMemoryOwner&) = delete;
    MappedMemoryOwner& operator=(const MappedMemoryOwner&) = delete;

    [[nodiscard]] const uint8_t* data() const noexcept {
        return mappedView ? mappedView : (ownedBuffer.empty() ? nullptr : ownedBuffer.data());
    }

    [[nodiscard]] size_t size() const noexcept {
        return mappedView ? mappedSize : ownedBuffer.size();
    }
};

struct DuplicatedReadHandleOwner {
    HANDLE hFile = INVALID_HANDLE_VALUE;

    explicit DuplicatedReadHandleOwner(HANDLE srcHandle) noexcept {
        if (srcHandle && srcHandle != INVALID_HANDLE_VALUE) {
            HANDLE dup = INVALID_HANDLE_VALUE;
            if (DuplicateHandle(
                    GetCurrentProcess(),
                    srcHandle,
                    GetCurrentProcess(),
                    &dup,
                    FILE_GENERIC_READ | SYNCHRONIZE,
                    FALSE,
                    0)) {
                hFile = dup;
            }
        }
    }

    ~DuplicatedReadHandleOwner() noexcept {
        if (hFile && hFile != INVALID_HANDLE_VALUE) {
            CloseHandle(hFile);
            hFile = INVALID_HANDLE_VALUE;
        }
    }

    DuplicatedReadHandleOwner(const DuplicatedReadHandleOwner&) = delete;
    DuplicatedReadHandleOwner& operator=(const DuplicatedReadHandleOwner&) = delete;

    [[nodiscard]] bool valid() const noexcept {
        return hFile != nullptr && hFile != INVALID_HANDLE_VALUE;
    }
};

// 安全计算 Seek 目标偏移（防 int64_t 溢出与负偏移）
bool computeSafeSeekTarget(
    uint64_t currentPos,
    uint64_t streamSize,
    int64_t moveDelta,
    DWORD origin,
    uint64_t& outNewPos
) noexcept {
    uint64_t base = 0;
    switch (origin) {
        case STREAM_SEEK_SET:
            base = 0;
            break;
        case STREAM_SEEK_CUR:
            base = currentPos;
            break;
        case STREAM_SEEK_END:
            base = streamSize;
            break;
        default:
            return false;
    }

    if (moveDelta < 0) {
        // 安全取绝对值（规避 INT64_MIN 溢出 UB）
        const uint64_t absDelta = (moveDelta == (std::numeric_limits<int64_t>::min)())
            ? (static_cast<uint64_t>((std::numeric_limits<int64_t>::max)()) + 1ULL)
            : static_cast<uint64_t>(-moveDelta);
        if (absDelta > base) {
            return false;
        }
        outNewPos = base - absDelta;
    } else {
        const uint64_t posDelta = static_cast<uint64_t>(moveDelta);
        if (posDelta > (std::numeric_limits<uint64_t>::max)() - base) {
            return false;
        }
        outNewPos = base + posDelta;
    }

    if (outNewPos > streamSize) {
        outNewPos = streamSize;
    }
    return true;
}

// Opens a regular, non-reparse disk file while pinning its directory link (never sets FILE_SHARE_DELETE)
// and preferring read-only share (no FILE_SHARE_WRITE) to prevent TOCTOU content replacement.
HANDLE openPinnedNonReparseFileForIFilter(const std::wstring& filePath, uint64_t& outFileSize) noexcept {
    outFileSize = 0;
    if (filePath.empty()) return INVALID_HANDLE_VALUE;

    constexpr DWORD kFlags = FILE_FLAG_SEQUENTIAL_SCAN | FILE_FLAG_OPEN_REPARSE_POINT;
    HANDLE hFile = CreateFileW(
        filePath.c_str(),
        GENERIC_READ,
        FILE_SHARE_READ,
        nullptr,
        OPEN_EXISTING,
        kFlags,
        nullptr
    );
    if (hFile == INVALID_HANDLE_VALUE && GetLastError() == ERROR_SHARING_VIOLATION) {
        // If actively held open by an editor (e.g. Word/Excel), allow FILE_SHARE_WRITE so live documents
        // remain searchable, while still omitting FILE_SHARE_DELETE so the file node cannot be swapped/renamed.
        hFile = CreateFileW(
            filePath.c_str(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            nullptr,
            OPEN_EXISTING,
            kFlags,
            nullptr
        );
    }
    if (hFile == INVALID_HANDLE_VALUE) {
        return INVALID_HANDLE_VALUE;
    }

    if (GetFileType(hFile) != FILE_TYPE_DISK) {
        CloseHandle(hFile);
        return INVALID_HANDLE_VALUE;
    }

    BY_HANDLE_FILE_INFORMATION info{};
    if (!GetFileInformationByHandle(hFile, &info) ||
        (info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0 ||
        isCloudPlaceholderAttributes(info.dwFileAttributes)) {
        CloseHandle(hFile);
        return INVALID_HANDLE_VALUE;
    }

    const uint64_t size = (static_cast<uint64_t>(info.nFileSizeHigh) << 32) |
                          static_cast<uint64_t>(info.nFileSizeLow);
    if (size == 0 || size > MaxIFilterFileBytes) {
        CloseHandle(hFile);
        return INVALID_HANDLE_VALUE;
    }

    outFileSize = size;
    return hFile;
}

bool verifyPathMatchesHandleIdentity(HANDLE hExpected, const std::wstring& localPath) noexcept {
    BY_HANDLE_FILE_INFORMATION expectedInfo{};
    if (!GetFileInformationByHandle(hExpected, &expectedInfo) ||
        (expectedInfo.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0) {
        return false;
    }

    HANDLE hProbe = CreateFileW(
        localPath.c_str(),
        FILE_READ_ATTRIBUTES,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_FLAG_OPEN_REPARSE_POINT,
        nullptr
    );
    if (hProbe == INVALID_HANDLE_VALUE) {
        return false;
    }
    BY_HANDLE_FILE_INFORMATION probeInfo{};
    const BOOL ok = GetFileInformationByHandle(hProbe, &probeInfo);
    CloseHandle(hProbe);
    if (!ok) return false;
    if ((probeInfo.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0) {
        return false;
    }

    return probeInfo.dwVolumeSerialNumber == expectedInfo.dwVolumeSerialNumber &&
           probeInfo.nFileIndexHigh == expectedInfo.nFileIndexHigh &&
           probeInfo.nFileIndexLow == expectedInfo.nFileIndexLow;
}

class MemoryViewReadStream final : public IStream {
public:
    MemoryViewReadStream(
        std::shared_ptr<const MappedMemoryOwner> memOwner,
        std::wstring leafName,
        std::shared_ptr<SharedStreamCancelState> cancelState
    ) noexcept
        : m_memOwner(std::move(memOwner))
        , m_leafName(std::move(leafName))
        , m_cancelState(std::move(cancelState)) {}

    bool hadInPageError() const noexcept { return m_inPageError.load(std::memory_order_acquire); }

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppvObject) override {
        try {
            if (!ppvObject) return E_POINTER;
            if (IsEqualIID(riid, IID_IUnknown) ||
                IsEqualIID(riid, IID_ISequentialStream) ||
                IsEqualIID(riid, IID_IStream)) {
                *ppvObject = static_cast<IStream*>(this);
                AddRef();
                return S_OK;
            }
            *ppvObject = nullptr;
            return E_NOINTERFACE;
        } catch (...) {
            return E_FAIL;
        }
    }

    ULONG STDMETHODCALLTYPE AddRef() override {
        return m_refCount.fetch_add(1, std::memory_order_relaxed) + 1;
    }

    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG next = m_refCount.fetch_sub(1, std::memory_order_acq_rel) - 1;
        if (next == 0) {
            delete this;
        }
        return next;
    }

    HRESULT STDMETHODCALLTYPE Read(void* pv, ULONG cb, ULONG* pcbRead) override {
        try {
            if (pcbRead) *pcbRead = 0;
            if (cb == 0) return S_OK;
            if (!pv) return STG_E_INVALIDPOINTER;
            if (m_inPageError.load(std::memory_order_acquire)) {
                return STG_E_READFAULT;
            }
            if (m_cancelState && m_cancelState->isAborted()) {
                return E_ABORT;
            }
            const uint8_t* data = m_memOwner ? m_memOwner->data() : nullptr;
            const size_t size = m_memOwner ? m_memOwner->size() : 0u;
            if (!data || m_pos >= size) {
                return S_FALSE;
            }

            const size_t avail = size - m_pos;
            const size_t toRead = (std::min)(static_cast<size_t>(cb), avail);
            bool pageErr = false;
            if (!safeMappedMemcpyEx(pv, data + m_pos, toRead, &pageErr)) {
                if (pageErr) {
                    m_inPageError.store(true, std::memory_order_release);
                }
                return STG_E_READFAULT;
            }

            m_pos += toRead;
            if (pcbRead) *pcbRead = static_cast<ULONG>(toRead);
            return (toRead == static_cast<size_t>(cb)) ? S_OK : S_FALSE;
        } catch (...) {
            return E_FAIL;
        }
    }

    HRESULT STDMETHODCALLTYPE Write(const void*, ULONG, ULONG* pcbWritten) override {
        try {
            if (pcbWritten) *pcbWritten = 0;
            return STG_E_ACCESSDENIED;
        } catch (...) {
            return E_FAIL;
        }
    }

    HRESULT STDMETHODCALLTYPE Seek(
        LARGE_INTEGER dlibMove,
        DWORD dwOrigin,
        ULARGE_INTEGER* plibNewPosition
    ) override {
        try {
            if (m_cancelState && m_cancelState->isAborted()) {
                return E_ABORT;
            }
            const uint64_t size = m_memOwner ? static_cast<uint64_t>(m_memOwner->size()) : 0ULL;
            uint64_t newPos = 0;
            if (!computeSafeSeekTarget(static_cast<uint64_t>(m_pos), size, dlibMove.QuadPart, dwOrigin, newPos)) {
                return STG_E_INVALIDFUNCTION;
            }
            m_pos = static_cast<size_t>(newPos);
            if (plibNewPosition) {
                plibNewPosition->QuadPart = newPos;
            }
            return S_OK;
        } catch (...) {
            return E_FAIL;
        }
    }

    HRESULT STDMETHODCALLTYPE SetSize(ULARGE_INTEGER) override { return STG_E_ACCESSDENIED; }
    HRESULT STDMETHODCALLTYPE CopyTo(IStream*, ULARGE_INTEGER, ULARGE_INTEGER*, ULARGE_INTEGER*) override {
        return E_NOTIMPL;
    }
    HRESULT STDMETHODCALLTYPE Commit(DWORD) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE Revert() override { return S_OK; }
    HRESULT STDMETHODCALLTYPE LockRegion(ULARGE_INTEGER, ULARGE_INTEGER, DWORD) override {
        return STG_E_INVALIDFUNCTION;
    }
    HRESULT STDMETHODCALLTYPE UnlockRegion(ULARGE_INTEGER, ULARGE_INTEGER, DWORD) override {
        return STG_E_INVALIDFUNCTION;
    }

    HRESULT STDMETHODCALLTYPE Stat(STATSTG* pstatstg, DWORD grfStatFlag) override {
        try {
            if (!pstatstg) return STG_E_INVALIDPOINTER;
            std::memset(pstatstg, 0, sizeof(*pstatstg));
            pstatstg->type = STGTY_STREAM;
            pstatstg->cbSize.QuadPart = m_memOwner ? static_cast<ULONGLONG>(m_memOwner->size()) : 0ULL;
            pstatstg->grfMode = STGM_READ | STGM_SHARE_DENY_NONE;
            if ((grfStatFlag & STATFLAG_NONAME) == 0 && !m_leafName.empty()) {
                const size_t byteLen = (m_leafName.size() + 1) * sizeof(wchar_t);
                auto* nameCopy = static_cast<OLECHAR*>(CoTaskMemAlloc(byteLen));
                if (!nameCopy) return E_OUTOFMEMORY;
                std::memcpy(nameCopy, m_leafName.c_str(), byteLen);
                pstatstg->pwcsName = nameCopy;
            }
            return S_OK;
        } catch (...) {
            return E_FAIL;
        }
    }

    HRESULT STDMETHODCALLTYPE Clone(IStream** ppstm) override {
        try {
            if (!ppstm) return STG_E_INVALIDPOINTER;
            auto* copy = new (std::nothrow) MemoryViewReadStream(
                m_memOwner, m_leafName, m_cancelState);
            if (!copy) {
                *ppstm = nullptr;
                return E_OUTOFMEMORY;
            }
            copy->m_pos = m_pos;
            *ppstm = copy;
            return S_OK;
        } catch (...) {
            if (ppstm) *ppstm = nullptr;
            return E_FAIL;
        }
    }

private:
    ~MemoryViewReadStream() = default;

    std::atomic<ULONG> m_refCount{1};
    std::shared_ptr<const MappedMemoryOwner> m_memOwner;
    size_t m_pos = 0;
    std::wstring m_leafName;
    std::shared_ptr<SharedStreamCancelState> m_cancelState;
    std::atomic<bool> m_inPageError{false};
};

// Direct IStream wrapper holding a shared duplicated Win32 read handle so Clone() and late
// COM references can never touch a closed/dangling file handle.
class FileHandleReadStream final : public IStream {
public:
    FileHandleReadStream(
        std::shared_ptr<const DuplicatedReadHandleOwner> handleOwner,
        uint64_t size,
        std::wstring leafName,
        std::shared_ptr<SharedStreamCancelState> cancelState
    ) noexcept
        : m_handleOwner(std::move(handleOwner))
        , m_size(size)
        , m_leafName(std::move(leafName))
        , m_cancelState(std::move(cancelState)) {}

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppvObject) override {
        try {
            if (!ppvObject) return E_POINTER;
            if (IsEqualIID(riid, IID_IUnknown) ||
                IsEqualIID(riid, IID_ISequentialStream) ||
                IsEqualIID(riid, IID_IStream)) {
                *ppvObject = static_cast<IStream*>(this);
                AddRef();
                return S_OK;
            }
            *ppvObject = nullptr;
            return E_NOINTERFACE;
        } catch (...) {
            return E_FAIL;
        }
    }

    ULONG STDMETHODCALLTYPE AddRef() override {
        return m_refCount.fetch_add(1, std::memory_order_relaxed) + 1;
    }

    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG next = m_refCount.fetch_sub(1, std::memory_order_acq_rel) - 1;
        if (next == 0) {
            delete this;
        }
        return next;
    }

    HRESULT STDMETHODCALLTYPE Read(void* pv, ULONG cb, ULONG* pcbRead) override {
        try {
            if (pcbRead) *pcbRead = 0;
            if (cb == 0) return S_OK;
            if (!pv) return STG_E_INVALIDPOINTER;
            if (m_cancelState && m_cancelState->isAborted()) {
                return E_ABORT;
            }
            if (!m_handleOwner || !m_handleOwner->valid() || m_pos >= m_size) {
                return S_FALSE;
            }

            const uint64_t avail = m_size - m_pos;
            const DWORD toRead = static_cast<DWORD>((std::min<uint64_t>)(static_cast<uint64_t>(cb), avail));
            LARGE_INTEGER seekTarget{};
            seekTarget.QuadPart = static_cast<LONGLONG>(m_pos);
            if (!SetFilePointerEx(m_handleOwner->hFile, seekTarget, nullptr, FILE_BEGIN)) {
                return STG_E_READFAULT;
            }

            DWORD bytesRead = 0;
            if (!ReadFile(m_handleOwner->hFile, pv, toRead, &bytesRead, nullptr)) {
                return STG_E_READFAULT;
            }
            m_pos += bytesRead;
            if (pcbRead) *pcbRead = bytesRead;
            return (bytesRead == cb) ? S_OK : S_FALSE;
        } catch (...) {
            return E_FAIL;
        }
    }

    HRESULT STDMETHODCALLTYPE Write(const void*, ULONG, ULONG* pcbWritten) override {
        try {
            if (pcbWritten) *pcbWritten = 0;
            return STG_E_ACCESSDENIED;
        } catch (...) {
            return E_FAIL;
        }
    }

    HRESULT STDMETHODCALLTYPE Seek(
        LARGE_INTEGER dlibMove,
        DWORD dwOrigin,
        ULARGE_INTEGER* plibNewPosition
    ) override {
        try {
            if (m_cancelState && m_cancelState->isAborted()) {
                return E_ABORT;
            }
            uint64_t newPos = 0;
            if (!computeSafeSeekTarget(m_pos, m_size, dlibMove.QuadPart, dwOrigin, newPos)) {
                return STG_E_INVALIDFUNCTION;
            }
            m_pos = newPos;
            if (plibNewPosition) {
                plibNewPosition->QuadPart = m_pos;
            }
            return S_OK;
        } catch (...) {
            return E_FAIL;
        }
    }

    HRESULT STDMETHODCALLTYPE SetSize(ULARGE_INTEGER) override { return STG_E_ACCESSDENIED; }
    HRESULT STDMETHODCALLTYPE CopyTo(IStream*, ULARGE_INTEGER, ULARGE_INTEGER*, ULARGE_INTEGER*) override {
        return E_NOTIMPL;
    }
    HRESULT STDMETHODCALLTYPE Commit(DWORD) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE Revert() override { return S_OK; }
    HRESULT STDMETHODCALLTYPE LockRegion(ULARGE_INTEGER, ULARGE_INTEGER, DWORD) override {
        return STG_E_INVALIDFUNCTION;
    }
    HRESULT STDMETHODCALLTYPE UnlockRegion(ULARGE_INTEGER, ULARGE_INTEGER, DWORD) override {
        return STG_E_INVALIDFUNCTION;
    }

    HRESULT STDMETHODCALLTYPE Stat(STATSTG* pstatstg, DWORD grfStatFlag) override {
        try {
            if (!pstatstg) return STG_E_INVALIDPOINTER;
            std::memset(pstatstg, 0, sizeof(*pstatstg));
            pstatstg->type = STGTY_STREAM;
            pstatstg->cbSize.QuadPart = m_size;
            pstatstg->grfMode = STGM_READ | STGM_SHARE_DENY_NONE;
            if ((grfStatFlag & STATFLAG_NONAME) == 0 && !m_leafName.empty()) {
                const size_t byteLen = (m_leafName.size() + 1) * sizeof(wchar_t);
                auto* nameCopy = static_cast<OLECHAR*>(CoTaskMemAlloc(byteLen));
                if (!nameCopy) return E_OUTOFMEMORY;
                std::memcpy(nameCopy, m_leafName.c_str(), byteLen);
                pstatstg->pwcsName = nameCopy;
            }
            return S_OK;
        } catch (...) {
            return E_FAIL;
        }
    }

    HRESULT STDMETHODCALLTYPE Clone(IStream** ppstm) override {
        try {
            if (!ppstm) return STG_E_INVALIDPOINTER;
            auto* copy = new (std::nothrow) FileHandleReadStream(
                m_handleOwner, m_size, m_leafName, m_cancelState);
            if (!copy) {
                *ppstm = nullptr;
                return E_OUTOFMEMORY;
            }
            copy->m_pos = m_pos;
            *ppstm = copy;
            return S_OK;
        } catch (...) {
            if (ppstm) *ppstm = nullptr;
            return E_FAIL;
        }
    }

private:
    ~FileHandleReadStream() = default;

    std::atomic<ULONG> m_refCount{1};
    std::shared_ptr<const DuplicatedReadHandleOwner> m_handleOwner;
    uint64_t m_size = 0;
    uint64_t m_pos = 0;
    std::wstring m_leafName;
    std::shared_ptr<SharedStreamCancelState> m_cancelState;
};

bool hasAnyReadableChar(std::wstring_view text) noexcept {
    for (wchar_t ch : text) {
        if (ch > 0x20 && ch != 0xFFFD) {
            return true;
        }
    }
    return false;
}

bool drainInitializedIFilter(
    IFilter* pFilter,
    std::wstring& outText,
    const std::shared_ptr<SharedStreamCancelState>& cancelState
) {
    ULONG initFlags = 0;
    const HRESULT hrInit = sehIFilterInit(
        pFilter,
        IFILTER_INIT_CANON_PARAGRAPHS |
        IFILTER_INIT_HARD_LINE_BREAKS |
        IFILTER_INIT_CANON_HYPHENS |
        IFILTER_INIT_CANON_SPACES |
        IFILTER_INIT_APPLY_INDEX_ATTRIBUTES,
        &initFlags
    );
    if (FAILED(hrInit)) {
        return false;
    }

    std::vector<wchar_t> chunkBuffer(IFilterChunkReadChars);
    size_t chunkCount = 0;
    while (outText.size() < MaxExtractedTotalChars) {
        if (cancelState && cancelState->isAborted()) {
            outText.clear();
            return false;
        }
        if (++chunkCount > 262144u) {
            break;
        }

        STAT_CHUNK chunk{};
        const HRESULT hrChunk = sehIFilterGetChunk(pFilter, &chunk);
        if (hrChunk == FILTER_E_END_OF_CHUNKS) {
            break;
        }
        if (hrChunk == FILTER_E_EMBEDDING_UNAVAILABLE || hrChunk == FILTER_E_LINK_UNAVAILABLE) {
            continue;
        }
        if (FAILED(hrChunk)) {
            break;
        }

        if ((chunk.flags & CHUNK_TEXT) == 0) {
            continue;
        }

        if (chunk.breakType != CHUNK_NO_BREAK && !outText.empty() && outText.back() != L'\n') {
            outText.push_back(L'\n');
        }

        size_t textReadsInChunk = 0;
        while (outText.size() < MaxExtractedTotalChars) {
            if (cancelState && cancelState->isAborted()) {
                outText.clear();
                return false;
            }
            if (++textReadsInChunk > 65536u) {
                break;
            }

            ULONG cwc = static_cast<ULONG>(chunkBuffer.size());
            const HRESULT hrText = sehIFilterGetText(pFilter, &cwc, chunkBuffer.data());
            if (FAILED(hrText) || cwc == 0) {
                break;
            }

            const size_t validCount = (std::min)(static_cast<size_t>(cwc), chunkBuffer.size());
            for (size_t i = 0; i < validCount && outText.size() < MaxExtractedTotalChars; ++i) {
                const wchar_t wc = chunkBuffer[i];
                if (wc == L'\0') continue;
                if (wc == L'\r') {
                    if (outText.empty() || outText.back() != L'\n') {
                        outText.push_back(L'\n');
                    }
                } else {
                    outText.push_back(wc);
                }
            }

            if (hrText == FILTER_S_LAST_TEXT) {
                break;
            }
        }
    }

    return hasAnyReadableChar(outText);
}

bool resolveVerifiedLocalPathFromHandle(HANDLE hFile, std::wstring& outCanonicalLocalPath) {
    outCanonicalLocalPath.clear();
    if (!hFile || hFile == INVALID_HANDLE_VALUE) return false;
    if (GetFileType(hFile) != FILE_TYPE_DISK) return false;

    BY_HANDLE_FILE_INFORMATION info{};
    if (!GetFileInformationByHandle(hFile, &info)) {
        return false;
    }
    if ((info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0) {
        return false;
    }

    wchar_t stackBuf[MAX_PATH + 8]{};
    DWORD len = GetFinalPathNameByHandleW(hFile, stackBuf, MAX_PATH + 4, VOLUME_NAME_DOS);
    if (len == 0) {
        return false;
    }

    std::wstring finalPath;
    if (len <= MAX_PATH + 4) {
        finalPath.assign(stackBuf, len);
    } else {
        std::wstring dynBuf(static_cast<size_t>(len) + 1, L'\0');
        const DWORD len2 = GetFinalPathNameByHandleW(hFile, dynBuf.data(), len + 1, VOLUME_NAME_DOS);
        if (len2 == 0 || len2 > len) return false;
        dynBuf.resize(len2);
        finalPath = std::move(dynBuf);
    }

    // Reject UNC/network targets so IPersistFile::Load never initiates remote SMB/WebDAV auth.
    if (finalPath.starts_with(L"\\\\?\\UNC\\") ||
        (finalPath.starts_with(L"\\\\") && !finalPath.starts_with(L"\\\\?\\"))) {
        return false;
    }
    if (finalPath.starts_with(L"\\\\?\\") && finalPath.size() >= 6 && finalPath[5] == L':') {
        finalPath.erase(0, 4);
    }
    if (!verifyPathMatchesHandleIdentity(hFile, finalPath)) {
        return false;
    }
    outCanonicalLocalPath = std::move(finalPath);
    return !outCanonicalLocalPath.empty();
}

bool isCjkOrFullwidthCodeUnit(uint16_t code) noexcept {
    return (code >= 0x4E00u && code <= 0x9FFFu) ||
           (code >= 0x3400u && code <= 0x4DBFu) ||
           (code >= 0x3000u && code <= 0x303Fu) ||
           (code >= 0xFF01u && code <= 0xFF5Eu) ||
           (code >= 0x2014u && code <= 0x2026u);
}

bool isPrintableAsciiOrWhitespaceCodeUnit(uint16_t code) noexcept {
    return (code >= 0x0020u && code <= 0x007Eu) ||
           code == 0x0009u || code == 0x000Au || code == 0x000Du;
}

bool isOle2FallbackExtension(std::wstring_view lowerExt) noexcept {
    return lowerExt == L"doc" || lowerExt == L"dot" ||
           lowerExt == L"xls" || lowerExt == L"xlt" ||
           lowerExt == L"ppt" || lowerExt == L"pot" ||
           lowerExt == L"wps" || lowerExt == L"wpt" ||
           lowerExt == L"et"  || lowerExt == L"ett" ||
           lowerExt == L"dps" || lowerExt == L"dpt" ||
           lowerExt == L"msg";
}

bool hasOle2Signature(const uint8_t* data, size_t size) noexcept {
    if (!data || size < 8) return false;
    uint8_t header[8]{};
    if (!safeMappedMemcpy(header, data, sizeof(header))) return false;
    static constexpr uint8_t kSig[8] = {0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1};
    return std::memcmp(header, kSig, sizeof(kSig)) == 0;
}

UINT resolveGbkCodePage() noexcept {
    static const UINT s_cp = IsValidCodePage(936) ? 936u : (IsValidCodePage(54936) ? 54936u : CP_ACP);
    return s_cp;
}

void scanUtf16LePhase(
    const uint8_t* data,
    size_t size,
    size_t parityOffset,
    std::wstring& outText,
    const CancellationCheck& isCancelled
) {
    if (size < parityOffset + 4) return;

    std::wstring run;
    run.reserve(128);
    size_t cjkCount = 0;
    size_t asciiAlphaNumCount = 0;
    size_t printableCount = 0;

    auto flushRun = [&]() {
        if (cjkCount >= 2 ||
            (cjkCount >= 1 && printableCount >= 3) ||
            (printableCount >= 5 && asciiAlphaNumCount >= 3)) {
            for (wchar_t ch : run) {
                if (outText.size() >= MaxExtractedTotalChars) break;
                if (ch == L'\r') {
                    if (outText.empty() || outText.back() != L'\n') {
                        outText.push_back(L'\n');
                    }
                } else {
                    outText.push_back(ch);
                }
            }
            if (!outText.empty() && outText.back() != L'\n' &&
                outText.size() < MaxExtractedTotalChars) {
                outText.push_back(L'\n');
            }
        }
        run.clear();
        cjkCount = 0;
        asciiAlphaNumCount = 0;
        printableCount = 0;
    };

    for (size_t offset = parityOffset; offset + 1 < size; offset += 2) {
        if (((offset - parityOffset) & (CancelCheckByteStride - 1)) == 0) {
            if (safeCheckCancelled(isCancelled)) {
                return;
            }
            if (outText.size() >= MaxExtractedTotalChars) {
                return;
            }
        }

        const uint16_t u16 = static_cast<uint16_t>(data[offset]) |
                             (static_cast<uint16_t>(data[offset + 1]) << 8);

        if (isCjkOrFullwidthCodeUnit(u16)) {
            run.push_back(static_cast<wchar_t>(u16));
            ++cjkCount;
            ++printableCount;
        } else if (isPrintableAsciiOrWhitespaceCodeUnit(u16)) {
            run.push_back(static_cast<wchar_t>(u16));
            if (u16 >= 0x20u) {
                ++printableCount;
                if ((u16 >= '0' && u16 <= '9') ||
                    (u16 >= 'A' && u16 <= 'Z') ||
                    (u16 >= 'a' && u16 <= 'z')) {
                    ++asciiAlphaNumCount;
                }
            }
        } else if (u16 >= 0xD800u && u16 <= 0xDBFFu && offset + 3 < size) {
            const uint16_t low = static_cast<uint16_t>(data[offset + 2]) |
                                 (static_cast<uint16_t>(data[offset + 3]) << 8);
            if (low >= 0xDC00u && low <= 0xDFFFu) {
                run.push_back(static_cast<wchar_t>(u16));
                run.push_back(static_cast<wchar_t>(low));
                ++cjkCount;
                ++printableCount;
                offset += 2;
            } else {
                flushRun();
            }
        } else {
            if (!run.empty()) {
                flushRun();
            }
        }
    }

    if (!run.empty()) {
        flushRun();
    }
}

void scanAnsiAndGbkRuns(
    const uint8_t* data,
    size_t size,
    std::wstring& outText,
    const CancellationCheck& isCancelled
) {
    const UINT cp = resolveGbkCodePage();
    std::string byteRun;
    byteRun.reserve(128);
    size_t gbkPairs = 0;
    size_t asciiAlphaNum = 0;

    auto flushByteRun = [&]() {
        if (gbkPairs >= 2 || (byteRun.size() >= 6 && asciiAlphaNum >= 4)) {
            const int wlen = MultiByteToWideChar(
                cp, 0, byteRun.data(), static_cast<int>(byteRun.size()), nullptr, 0);
            if (wlen > 0 && outText.size() + static_cast<size_t>(wlen) + 1 <= MaxExtractedTotalChars) {
                std::wstring decoded(static_cast<size_t>(wlen), L'\0');
                MultiByteToWideChar(
                    cp, 0, byteRun.data(), static_cast<int>(byteRun.size()), decoded.data(), wlen);
                for (wchar_t ch : decoded) {
                    if (ch == L'\r') {
                        if (outText.empty() || outText.back() != L'\n') outText.push_back(L'\n');
                    } else if (ch >= 0x20 || ch == L'\n' || ch == L'\t') {
                        outText.push_back(ch);
                    }
                }
                if (!outText.empty() && outText.back() != L'\n') {
                    outText.push_back(L'\n');
                }
            }
        }
        byteRun.clear();
        gbkPairs = 0;
        asciiAlphaNum = 0;
    };

    size_t i = 0;
    while (i < size) {
        if ((i & (CancelCheckByteStride - 1)) == 0) {
            if (safeCheckCancelled(isCancelled)) return;
            if (outText.size() >= MaxExtractedTotalChars) return;
        }

        const uint8_t b = data[i];
        if ((b >= 0x20 && b <= 0x7E) || b == '\t' || b == '\n' || b == '\r') {
            byteRun.push_back(static_cast<char>(b));
            if ((b >= '0' && b <= '9') || (b >= 'A' && b <= 'Z') || (b >= 'a' && b <= 'z')) {
                ++asciiAlphaNum;
            }
            ++i;
        } else if (b >= 0xB0 && b <= 0xF7 && i + 1 < size) {
            const uint8_t b2 = data[i + 1];
            if (b2 >= 0xA1 && b2 <= 0xFE) {
                byteRun.push_back(static_cast<char>(b));
                byteRun.push_back(static_cast<char>(b2));
                ++gbkPairs;
                i += 2;
            } else {
                if (!byteRun.empty()) flushByteRun();
                ++i;
            }
        } else {
            if (!byteRun.empty()) flushByteRun();
            ++i;
        }
    }

    if (!byteRun.empty()) {
        flushByteRun();
    }
}

} // namespace

WindowsIFilterExtractor::WindowsIFilterExtractor() {
    // 单一事实源：与 IContentExtractor.h::kWindowsIFilterExtensions 100% 同源（已移除 .eml）
    for (const std::wstring_view ext : kWindowsIFilterExtensions) {
        m_supportedExts.emplace(ext);
    }
}

bool WindowsIFilterExtractor::canHandle(std::wstring_view extension) const {
    const std::wstring lowerExt = ContentFormatFilter::normalizeExt(extension);
    if (lowerExt.empty()) return false;
    return m_supportedExts.find(lowerExt) != m_supportedExts.end();
}

IStream* WindowsIFilterExtractor::createMemoryViewReadStreamForTest(
    std::vector<uint8_t> ownedBytes,
    std::wstring leafName,
    CancellationCheck isCancelled,
    uint64_t deadlineTick
) {
    try {
        auto owner = std::make_shared<MappedMemoryOwner>();
        owner->ownedBuffer = std::move(ownedBytes);
        auto cancelState = std::make_shared<SharedStreamCancelState>();
        cancelState->cancelFlag = std::make_shared<std::atomic<bool>>(false);
        cancelState->callback = std::move(isCancelled);
        cancelState->deadlineTick = deadlineTick;
        return new (std::nothrow) MemoryViewReadStream(
            std::move(owner), std::move(leafName), std::move(cancelState));
    } catch (...) {
        return nullptr;
    }
}

IStream* WindowsIFilterExtractor::createFileHandleReadStreamForTest(
    void* rawHandle,
    uint64_t fileSize,
    std::wstring leafName,
    CancellationCheck isCancelled,
    uint64_t deadlineTick
) {
    try {
        auto handleOwner = std::make_shared<DuplicatedReadHandleOwner>(static_cast<HANDLE>(rawHandle));
        if (!handleOwner->valid()) {
            return nullptr;
        }
        auto cancelState = std::make_shared<SharedStreamCancelState>();
        cancelState->cancelFlag = std::make_shared<std::atomic<bool>>(false);
        cancelState->callback = std::move(isCancelled);
        cancelState->deadlineTick = deadlineTick;
        return new (std::nothrow) FileHandleReadStream(
            std::move(handleOwner), fileSize, std::move(leafName), std::move(cancelState));
    } catch (...) {
        return nullptr;
    }
}

bool WindowsIFilterExtractor::extractViaSystemIFilterInWorkerProcess(
    void* rawHandle,
    const std::wstring& fileHintPath,
    bool allowPathFallback,
    uint32_t timeoutMs,
    std::wstring& outText
) {
    outText.clear();
    // 架构红线硬拦截：非隔离 Worker 子进程严禁直接调用 query.dll / COM IFilter！
    if (!isInsideIFilterWorkerProcess()) {
        return false;
    }

    const HANDLE hFile = static_cast<HANDLE>(rawHandle);
    if (!hFile || hFile == INVALID_HANDLE_VALUE) {
        return false;
    }

    BY_HANDLE_FILE_INFORMATION handleInfo{};
    if (GetFileType(hFile) != FILE_TYPE_DISK ||
        !GetFileInformationByHandle(hFile, &handleInfo) ||
        (handleInfo.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0 ||
        isCloudPlaceholderAttributes(handleInfo.dwFileAttributes)) {
        return false;
    }
    const uint64_t handleFileSize = (static_cast<uint64_t>(handleInfo.nFileSizeHigh) << 32) |
                                    static_cast<uint64_t>(handleInfo.nFileSizeLow);
    if (handleFileSize == 0 || handleFileSize > MaxIFilterFileBytes) {
        return false;
    }

    const QueryDllFunctions& fns = resolveQueryDllFunctionsForWorkerOnly();
    if (!fns.bindIFilterFromStream && !fns.loadIFilter) {
        return false;
    }

    try {
        const ULONGLONG effectiveDuration = (timeoutMs > 0u)
            ? static_cast<ULONGLONG>(timeoutMs)
            : MaxIFilterExtractDurationMs;
        const ULONGLONG deadlineTick = GetTickCount64() + effectiveDuration;
        auto cancelState = std::make_shared<SharedStreamCancelState>();
        cancelState->cancelFlag = std::make_shared<std::atomic<bool>>(false);
        cancelState->deadlineTick = deadlineTick;

        bool encounteredInPageError = false;

        // 1. Primary path: bind IFilter directly to an owned mapped view or duplicated handle IStream
        //    (invokes IPersistStream::Load without reopening any filesystem path).
        if (fns.bindIFilterFromStream) {
            IStream* stream = nullptr;
            MemoryViewReadStream* memStream = nullptr;

            HANDLE hMapping = CreateFileMappingW(hFile, nullptr, PAGE_READONLY, 0, 0, nullptr);
            if (hMapping) {
                const size_t mapSize = static_cast<size_t>(handleFileSize);
                const auto* pView = static_cast<const uint8_t*>(
                    MapViewOfFile(hMapping, FILE_MAP_READ, 0, 0, mapSize));
                if (pView) {
                    auto memOwner = std::make_shared<MappedMemoryOwner>();
                    memOwner->hMapping = hMapping;
                    memOwner->mappedView = pView;
                    memOwner->mappedSize = mapSize;
                    memStream = new (std::nothrow) MemoryViewReadStream(
                        std::move(memOwner),
                        extractLeafFileName(fileHintPath),
                        cancelState
                    );
                    stream = memStream;
                } else {
                    CloseHandle(hMapping);
                }
            }

            if (!stream) {
                auto dupOwner = std::make_shared<DuplicatedReadHandleOwner>(hFile);
                if (dupOwner->valid()) {
                    stream = new (std::nothrow) FileHandleReadStream(
                        std::move(dupOwner),
                        handleFileSize,
                        extractLeafFileName(fileHintPath),
                        cancelState
                    );
                }
            }

            if (stream) {
                struct StreamReleaser {
                    IStream* ptr;
                    ~StreamReleaser() {
                        sehSafeReleaseUnknown(ptr);
                    }
                } streamGuard{stream};

                IFilter* pFilter = nullptr;
                const HRESULT hrBind = sehBindIFilterFromStream(
                    fns.bindIFilterFromStream,
                    stream,
                    reinterpret_cast<void**>(&pFilter)
                );
                if (memStream && memStream->hadInPageError()) {
                    encounteredInPageError = true;
                }
                if (SUCCEEDED(hrBind) && pFilter) {
                    struct FilterReleaser {
                        IFilter* ptr;
                        ~FilterReleaser() {
                            sehSafeReleaseUnknown(ptr);
                        }
                    } filterGuard{pFilter};

                    if (!encounteredInPageError &&
                        drainInitializedIFilter(pFilter, outText, cancelState)) {
                        return true;
                    }
                    if (memStream && memStream->hadInPageError()) {
                        encounteredInPageError = true;
                    }
                    outText.clear();
                }
            }
        }

        if (encounteredInPageError || !allowPathFallback || cancelState->isAborted()) {
            outText.clear();
            return false;
        }

        // 2. Fallback for IPersistFile-only IFilters (only allowed when Worker runs under
        //    the caller's own user token): hFile remains pinned without FILE_SHARE_DELETE.
        if (fns.loadIFilter) {
            std::wstring verifiedLocalPath;
            if (resolveVerifiedLocalPathFromHandle(hFile, verifiedLocalPath)) {
                IFilter* pFilter = nullptr;
                const HRESULT hrLoad = sehLoadIFilterByPath(
                    fns.loadIFilter,
                    verifiedLocalPath.c_str(),
                    reinterpret_cast<void**>(&pFilter)
                );
                if (SUCCEEDED(hrLoad) && pFilter) {
                    struct FilterReleaser {
                        IFilter* ptr;
                        ~FilterReleaser() {
                            sehSafeReleaseUnknown(ptr);
                        }
                    } filterGuard{pFilter};

                    if (verifyPathMatchesHandleIdentity(hFile, verifiedLocalPath) &&
                        drainInitializedIFilter(pFilter, outText, cancelState)) {
                        return true;
                    }
                    outText.clear();
                }
            }
        }
    } catch (...) {
        outText.clear();
        return false;
    }

    return false;
}

bool WindowsIFilterExtractor::extractViaSystemIFilterFromHandle(
    void* rawHandle,
    const std::wstring& fileHintPath,
    const uint8_t* /*mappedData*/,
    size_t /*mappedSize*/,
    std::wstring& outText,
    const CancellationCheck& isCancelled
) {
    outText.clear();
    if (safeCheckCancelled(isCancelled)) return false;

    const HANDLE hFile = static_cast<HANDLE>(rawHandle);
    if (!hFile || hFile == INVALID_HANDLE_VALUE) {
        return false;
    }

    // 若已在 `--ifilter-worker` 隔离短命子进程中，直接走受控单次 STA COM 提取（避免套娃递归）
    if (isInsideIFilterWorkerProcess()) {
        return extractViaSystemIFilterInWorkerProcess(
            hFile, fileHintPath, /*allowPathFallback=*/true, kDefaultIFilterWorkerTimeoutMs, outText);
    }

    const FileCacheStamp stamp = queryFileCacheStampByHandle(hFile);
    if (!stamp.valid || stamp.fileSize == 0 || stamp.fileSize > MaxIFilterFileBytes) {
        return false;
    }

    const std::wstring lowerExt = extractNormalizedLowerExt(fileHintPath);
    OutOfProcessIFilterResult res = runOutOfProcessIFilterExtraction(
        hFile,
        fileHintPath,
        lowerExt,
        stamp.fileSize,
        stamp.lastWriteTime,
        isCancelled,
        kDefaultIFilterWorkerTimeoutMs
    );
    if (res.outcome == OutOfProcessIFilterOutcome::ExtractedOk && !res.extractedText.empty()) {
        outText = std::move(res.extractedText);
        return true;
    }
    return false;
}

bool WindowsIFilterExtractor::extractViaSystemIFilter(
    const std::wstring& filePath,
    std::wstring& outText,
    const CancellationCheck& isCancelled
) {
    outText.clear();
    if (safeCheckCancelled(isCancelled)) return false;

    uint64_t fileSize = 0;
    HANDLE hFile = openPinnedNonReparseFileForIFilter(filePath, fileSize);
    if (hFile == INVALID_HANDLE_VALUE) {
        return false;
    }
    struct HandleCloser {
        HANDLE h;
        ~HandleCloser() {
            if (h && h != INVALID_HANDLE_VALUE) CloseHandle(h);
        }
    } fileCloser{hFile};

    return extractViaSystemIFilterFromHandle(hFile, filePath, nullptr, 0, outText, isCancelled);
}

bool WindowsIFilterExtractor::extractViaBinaryTextScan(
    const uint8_t* data,
    size_t size,
    std::wstring& outText,
    const CancellationCheck& isCancelled
) {
    outText.clear();
    if (!data || size == 0) return false;
    const size_t scanLen = (std::min)(size, MaxBinaryFallbackScanBytes);

    std::vector<uint8_t> residentBytes;
    bool inPageError = false;
    if (!copyMappedViewSafe(data, scanLen, residentBytes, inPageError, isCancelled) || inPageError) {
        return false;
    }

    scanUtf16LePhase(residentBytes.data(), residentBytes.size(), 0, outText, isCancelled);
    if (safeCheckCancelled(isCancelled)) {
        outText.clear();
        return false;
    }

    // BIFF8 / variable-prefix records in .xls/.doc may align UTF-16LE strings on odd byte offsets
    scanUtf16LePhase(residentBytes.data(), residentBytes.size(), 1, outText, isCancelled);
    if (safeCheckCancelled(isCancelled)) {
        outText.clear();
        return false;
    }

    scanAnsiAndGbkRuns(residentBytes.data(), residentBytes.size(), outText, isCancelled);
    if (safeCheckCancelled(isCancelled)) {
        outText.clear();
        return false;
    }

    return hasAnyReadableChar(outText);
}

bool WindowsIFilterExtractor::extractDocumentText(
    const std::wstring& filePath,
    std::wstring_view lowerExt,
    std::wstring& outText,
    const CancellationCheck& isCancelled
) {
    outText.clear();
    if (safeCheckCancelled(isCancelled)) return false;

    uint64_t fileSize = 0;
    HANDLE hFile = openPinnedNonReparseFileForIFilter(filePath, fileSize);
    if (hFile == INVALID_HANDLE_VALUE) {
        return false;
    }

    struct HandleCloser {
        HANDLE h;
        ~HandleCloser() {
            if (h && h != INVALID_HANDLE_VALUE) CloseHandle(h);
        }
    } fileCloser{hFile};

    const FileCacheStamp stamp = queryFileCacheStampByHandle(hFile);
    if (!stamp.valid || stamp.fileSize == 0 || stamp.fileSize > MaxIFilterFileBytes) {
        return false;
    }

    if (isInsideIFilterWorkerProcess()) {
        if (extractViaSystemIFilterInWorkerProcess(
                hFile, filePath, /*allowPathFallback=*/true, kDefaultIFilterWorkerTimeoutMs, outText)) {
            return true;
        }
    } else {
        OutOfProcessIFilterResult workerRes = runOutOfProcessIFilterExtraction(
            hFile,
            filePath,
            lowerExt,
            stamp.fileSize,
            stamp.lastWriteTime,
            isCancelled,
            kDefaultIFilterWorkerTimeoutMs
        );
        if (workerRes.outcome == OutOfProcessIFilterOutcome::ExtractedOk && !workerRes.extractedText.empty()) {
            outText = std::move(workerRes.extractedText);
            return true;
        }
        if (workerRes.outcome == OutOfProcessIFilterOutcome::Cancelled || safeCheckCancelled(isCancelled)) {
            outText.clear();
            return false;
        }
    }

    const size_t mapSize = static_cast<size_t>(stamp.fileSize);
    HANDLE hMapping = CreateFileMappingW(hFile, nullptr, PAGE_READONLY, 0, 0, nullptr);
    if (!hMapping) {
        return false;
    }
    HandleCloser mapCloser{hMapping};

    const auto* pData = static_cast<const uint8_t*>(MapViewOfFile(hMapping, FILE_MAP_READ, 0, 0, mapSize));
    if (!pData) {
        return false;
    }
    struct ViewUnmapper {
        const void* ptr;
        ~ViewUnmapper() {
            if (ptr) UnmapViewOfFile(ptr);
        }
    } viewGuard{pData};

    if (!isOle2FallbackExtension(lowerExt) && !hasOle2Signature(pData, mapSize)) {
        return false;
    }

    return extractViaBinaryTextScan(pData, mapSize, outText, isCancelled);
}

bool WindowsIFilterExtractor::searchContent(
    const std::wstring& filePath,
    std::wstring_view queryPattern,
    bool caseSensitive,
    std::vector<ContentSnippet>& outSnippets,
    size_t maxSnippetsPerFile
) {
    return searchContentTerms(
        filePath,
        splitQueryPatternTerms(queryPattern),
        caseSensitive,
        outSnippets,
        maxSnippetsPerFile,
        {}
    );
}

bool WindowsIFilterExtractor::searchContentTerms(
    const std::wstring& filePath,
    const std::vector<std::wstring>& queryTerms,
    bool caseSensitive,
    std::vector<ContentSnippet>& outSnippets,
    size_t maxSnippetsPerFile,
    const CancellationCheck& isCancelled
) {
    if (queryTerms.empty() || safeCheckCancelled(isCancelled)) {
        return false;
    }

    // Open pinned GENERIC_READ handle FIRST so NTFS ACLs and reparse checks are enforced under
    // client impersonation BEFORE consulting ContentTextCache.
    uint64_t verifiedSize = 0;
    HANDLE hFile = openPinnedNonReparseFileForIFilter(filePath, verifiedSize);
    if (hFile == INVALID_HANDLE_VALUE) {
        return false;
    }

    struct HandleCloser {
        HANDLE h;
        ~HandleCloser() {
            if (h && h != INVALID_HANDLE_VALUE) CloseHandle(h);
        }
    } fileCloser{hFile};

    const FileCacheStamp stamp = queryFileCacheStampByHandle(hFile);
    if (!stamp.valid || stamp.fileSize == 0 || stamp.fileSize > MaxIFilterFileBytes) {
        return false;
    }

    std::wstring extractedText;
    bool cacheTruncated = false;
    bool cacheHit = ContentTextCache::instance().tryGetWithTruncation(
        filePath, stamp.fileSize, stamp.lastWriteTime, extractedText, cacheTruncated);
    if (cacheHit && cacheTruncated) {
        if (matchDocumentTextAndBuildSnippets(
                extractedText, queryTerms, caseSensitive, outSnippets, maxSnippetsPerFile, isCancelled)) {
            return true;
        }
        cacheHit = false;
        extractedText.clear();
    }

    if (!cacheHit) {
        const std::wstring lowerExt = extractNormalizedLowerExt(filePath);
        bool extracted = false;
        bool workerTrippedBreaker = false;

        if (isInsideIFilterWorkerProcess()) {
            extracted = extractViaSystemIFilterInWorkerProcess(
                hFile, filePath, /*allowPathFallback=*/true, kDefaultIFilterWorkerTimeoutMs, extractedText);
        } else {
            OutOfProcessIFilterResult workerRes = runOutOfProcessIFilterExtraction(
                hFile,
                filePath,
                lowerExt,
                stamp.fileSize,
                stamp.lastWriteTime,
                isCancelled,
                kDefaultIFilterWorkerTimeoutMs
            );
            workerTrippedBreaker = workerRes.circuitBreakerTripped;
            if (workerRes.outcome == OutOfProcessIFilterOutcome::Cancelled) {
                return false;
            }
            if (workerRes.outcome == OutOfProcessIFilterOutcome::ExtractedOk && !workerRes.extractedText.empty()) {
                extractedText = std::move(workerRes.extractedText);
                extracted = true;
            }
        }

        // 若隔离 Worker 崩溃/超时/不可用/未提取到文本，对 OLE2 老文档优雅降级至纯内存安全的二进制扫描
        if (!extracted && !safeCheckCancelled(isCancelled)) {
            const size_t mapSize = static_cast<size_t>(stamp.fileSize);
            HANDLE hMapping = CreateFileMappingW(hFile, nullptr, PAGE_READONLY, 0, 0, nullptr);
            if (hMapping) {
                HandleCloser mapCloser{hMapping};
                const auto* pData = static_cast<const uint8_t*>(
                    MapViewOfFile(hMapping, FILE_MAP_READ, 0, 0, mapSize));
                if (pData) {
                    struct ViewUnmapper {
                        const void* ptr;
                        ~ViewUnmapper() {
                            if (ptr) UnmapViewOfFile(ptr);
                        }
                    } viewGuard{pData};

                    if (isOle2FallbackExtension(lowerExt) || hasOle2Signature(pData, mapSize)) {
                        extracted = extractViaBinaryTextScan(pData, mapSize, extractedText, isCancelled);
                    }
                }
            }
        }

        if (safeCheckCancelled(isCancelled)) {
            return false;
        }

        // 若 Worker 正常提取成功或二进制降级提取到文本则缓存；仅在未触发崩溃/超时熔断时缓存空结果
        if (extracted || !workerTrippedBreaker) {
            ContentTextCache::instance().put(filePath, stamp.fileSize, stamp.lastWriteTime, extractedText);
        }
    }

    if (extractedText.empty()) {
        return false;
    }

    return matchDocumentTextAndBuildSnippets(
        extractedText,
        queryTerms,
        caseSensitive,
        outSnippets,
        maxSnippetsPerFile,
        isCancelled
    );
}

} // namespace tools3000::service::content
