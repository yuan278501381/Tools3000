#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinOleDragDrop — 贴图原生 OLE 文件拖出引擎 (IDropSource + IDataObject + DoDragDrop)
//
// 职责:
//   1. 实现标准无泄漏 COM 契约：PinDropSource (IDropSource) 与 PinFileDataObject (IDataObject)
//      支持 CF_HDROP + TYMED_HGLOBAL 与 SHCreateStdEnumFmtEtc，可 100% 原生拖入
//      微信、QQ、Telegram、浏览器上传框及 Windows 资源管理器
//   2. writeTempPinDragFile：若为现存 GIF 动图文件直接零开销复用原路径；否则编码为无损 PNG
//      落盘至 %TEMP%\Tools3000\DragOut\Tools3000_Pin_<timestamp>_<seq>.png，并顺带清理
//      超过 2 小时的历史残留文件，杜绝磁盘堆积
//   3. startImageFileDrag：自动维护 OLE 线程环境并发起 ::DoDragDrop(..., DROPEFFECT_COPY, ...)
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINOLEDRAGDROP_H
#define TOOLS3000_CAPTURE_PINOLEDRAGDROP_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/PinFileNamingPolicy.h"
#include "core/utils/WinUtils.h"
#include <windows.h>
#include <ole2.h>
#include <shlobj.h>
#include <wrl/client.h>

#include <opencv2/core.hpp>
#include <opencv2/imgcodecs.hpp>

#include <atomic>
#include <chrono>
#include <cstdint>
#include <cstring>
#include <cwchar>
#include <filesystem>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace tools3000::capture {

/// 标准 OLE IDropSource 实现（支持 Esc 取消、左键松开完成投递、系统默认拖拽光标）
class PinDropSource final : public IDropSource {
public:
    PinDropSource() noexcept = default;

    // IUnknown
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppvObject) override {
        if (!ppvObject) return E_POINTER;
        *ppvObject = nullptr;
        if (riid == IID_IUnknown || riid == IID_IDropSource) {
            *ppvObject = static_cast<IDropSource*>(this);
            AddRef();
            return S_OK;
        }
        return E_NOINTERFACE;
    }

    ULONG STDMETHODCALLTYPE AddRef() override {
        return m_refCount.fetch_add(1, std::memory_order_relaxed) + 1;
    }

    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG remaining = m_refCount.fetch_sub(1, std::memory_order_acq_rel) - 1;
        if (remaining == 0) {
            delete this;
        }
        return remaining;
    }

    // IDropSource
    HRESULT STDMETHODCALLTYPE QueryContinueDrag(BOOL fEscapePressed, DWORD grfKeyState) override {
        if (fEscapePressed) {
            return DRAGDROP_S_CANCEL;
        }
        if ((grfKeyState & MK_LBUTTON) == 0) {
            return DRAGDROP_S_DROP;
        }
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE GiveFeedback(DWORD /*dwEffect*/) override {
        return DRAGDROP_S_USEDEFAULTCURSORS;
    }

private:
    ~PinDropSource() noexcept = default;
    std::atomic<ULONG> m_refCount{1};
};

/// 标准 OLE IDataObject 实现（提供单个本地文件路径的 CF_HDROP + TYMED_HGLOBAL 数据）
class PinFileDataObject final : public IDataObject {
public:
    explicit PinFileDataObject(std::wstring filePath)
        : m_filePath(std::move(filePath)) {}

    // IUnknown
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid, void** ppvObject) override {
        if (!ppvObject) return E_POINTER;
        *ppvObject = nullptr;
        if (riid == IID_IUnknown || riid == IID_IDataObject) {
            *ppvObject = static_cast<IDataObject*>(this);
            AddRef();
            return S_OK;
        }
        return E_NOINTERFACE;
    }

    ULONG STDMETHODCALLTYPE AddRef() override {
        return m_refCount.fetch_add(1, std::memory_order_relaxed) + 1;
    }

    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG remaining = m_refCount.fetch_sub(1, std::memory_order_acq_rel) - 1;
        if (remaining == 0) {
            delete this;
        }
        return remaining;
    }

    // IDataObject
    HRESULT STDMETHODCALLTYPE GetData(FORMATETC* pFormatEtcIn, STGMEDIUM* pMedium) override {
        if (!pFormatEtcIn || !pMedium) {
            return E_INVALIDARG;
        }
        std::memset(pMedium, 0, sizeof(STGMEDIUM));

        const HRESULT matchHr = validateFormatEtc(*pFormatEtcIn);
        if (FAILED(matchHr)) {
            return matchHr;
        }
        if (m_filePath.empty()) {
            return DV_E_FORMATETC;
        }

        // 构造 DROPFILES + 双 NULL 终止 UTF-16 路径（CF_HDROP 协议标准）
        const size_t pathCharsWithDoubleNull = m_filePath.size() + 2u;
        const size_t totalBytes = sizeof(DROPFILES) + pathCharsWithDoubleNull * sizeof(wchar_t);

        HGLOBAL hGlobal = ::GlobalAlloc(GHND | GMEM_SHARE, totalBytes);
        if (!hGlobal) {
            return E_OUTOFMEMORY;
        }

        void* mem = ::GlobalLock(hGlobal);
        if (!mem) {
            ::GlobalFree(hGlobal);
            return E_OUTOFMEMORY;
        }

        auto* dropFiles = static_cast<DROPFILES*>(mem);
        dropFiles->pFiles = static_cast<DWORD>(sizeof(DROPFILES));
        dropFiles->pt = {0, 0};
        dropFiles->fNC = FALSE;
        dropFiles->fWide = TRUE;

        auto* pathDst = reinterpret_cast<wchar_t*>(static_cast<uint8_t*>(mem) + sizeof(DROPFILES));
        std::wmemcpy(pathDst, m_filePath.c_str(), m_filePath.size());
        pathDst[m_filePath.size()] = L'\0';
        pathDst[m_filePath.size() + 1u] = L'\0';

        ::GlobalUnlock(hGlobal);

        pMedium->tymed = TYMED_HGLOBAL;
        pMedium->hGlobal = hGlobal;
        pMedium->pUnkForRelease = nullptr;
        return S_OK;
    }

    HRESULT STDMETHODCALLTYPE GetDataHere(FORMATETC* /*pFormatEtc*/, STGMEDIUM* /*pMedium*/) override {
        return E_NOTIMPL;
    }

    HRESULT STDMETHODCALLTYPE QueryGetData(FORMATETC* pFormatEtc) override {
        if (!pFormatEtc) {
            return E_INVALIDARG;
        }
        return validateFormatEtc(*pFormatEtc);
    }

    HRESULT STDMETHODCALLTYPE GetCanonicalFormatEtc(FORMATETC* /*pFormatEtcIn*/,
                                                    FORMATETC* pFormatEtcOut) override {
        if (!pFormatEtcOut) {
            return E_INVALIDARG;
        }
        pFormatEtcOut->ptd = nullptr;
        return DATA_S_SAMEFORMATETC;
    }

    HRESULT STDMETHODCALLTYPE SetData(FORMATETC* /*pFormatEtc*/,
                                      STGMEDIUM* /*pMedium*/,
                                      BOOL /*fRelease*/) override {
        return E_NOTIMPL;
    }

    HRESULT STDMETHODCALLTYPE EnumFormatEtc(DWORD dwDirection,
                                            IEnumFORMATETC** ppEnumFormatEtc) override {
        if (!ppEnumFormatEtc) {
            return E_POINTER;
        }
        *ppEnumFormatEtc = nullptr;
        if (dwDirection != DATADIR_GET) {
            return E_NOTIMPL;
        }
        FORMATETC fmt{};
        fmt.cfFormat = CF_HDROP;
        fmt.ptd = nullptr;
        fmt.dwAspect = DVASPECT_CONTENT;
        fmt.lindex = -1;
        fmt.tymed = TYMED_HGLOBAL;
        return ::SHCreateStdEnumFmtEtc(1, &fmt, ppEnumFormatEtc);
    }

    HRESULT STDMETHODCALLTYPE DAdvise(FORMATETC* /*pFormatEtc*/,
                                      DWORD /*advf*/,
                                      IAdviseSink* /*pAdvSink*/,
                                      DWORD* /*pdwConnection*/) override {
        return OLE_E_ADVISENOTSUPPORTED;
    }

    HRESULT STDMETHODCALLTYPE DUnadvise(DWORD /*dwConnection*/) override {
        return OLE_E_ADVISENOTSUPPORTED;
    }

    HRESULT STDMETHODCALLTYPE EnumDAdvise(IEnumSTATDATA** /*ppEnumAdvise*/) override {
        return OLE_E_ADVISENOTSUPPORTED;
    }

private:
    ~PinFileDataObject() noexcept = default;

    static HRESULT validateFormatEtc(const FORMATETC& fmt) noexcept {
        if (fmt.cfFormat != CF_HDROP) {
            return DV_E_FORMATETC;
        }
        if (fmt.dwAspect != DVASPECT_CONTENT) {
            return DV_E_DVASPECT;
        }
        if (fmt.lindex != -1) {
            return DV_E_LINDEX;
        }
        if ((fmt.tymed & TYMED_HGLOBAL) == 0) {
            return DV_E_TYMED;
        }
        return S_OK;
    }

    std::wstring m_filePath;
    std::atomic<ULONG> m_refCount{1};
};

namespace detail {

class ScopedOleInit {
public:
    ScopedOleInit() noexcept {
        const HRESULT hr = ::OleInitialize(nullptr);
        if (hr == S_OK || hr == S_FALSE) {
            m_shouldUninit = true;
            m_ready = true;
        } else {
            m_shouldUninit = false;
            m_ready = false;
        }
    }

    ~ScopedOleInit() noexcept {
        if (m_shouldUninit) {
            ::OleUninitialize();
        }
    }

    ScopedOleInit(const ScopedOleInit&) = delete;
    ScopedOleInit& operator=(const ScopedOleInit&) = delete;

    bool ready() const noexcept { return m_ready; }

private:
    bool m_shouldUninit = false;
    bool m_ready = false;
};

inline bool writeAllBytesToFileW(const std::wstring& path, const std::vector<uint8_t>& data) noexcept {
    if (path.empty() || data.empty()) return false;
    HANDLE hFile = ::CreateFileW(
        path.c_str(),
        GENERIC_WRITE,
        FILE_SHARE_READ,
        nullptr,
        CREATE_ALWAYS,
        FILE_ATTRIBUTE_NORMAL,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) {
        return false;
    }
    bool ok = true;
    size_t offset = 0;
    while (offset < data.size()) {
        const size_t remaining = data.size() - offset;
        const DWORD chunk = static_cast<DWORD>(remaining > 0x40000000u ? 0x40000000u : remaining);
        DWORD written = 0;
        if (!::WriteFile(hFile, data.data() + offset, chunk, &written, nullptr) || written == 0) {
            ok = false;
            break;
        }
        offset += written;
    }
    ::CloseHandle(hFile);
    return ok;
}

inline void cleanupExpiredDragOutFiles(const std::filesystem::path& dir) noexcept {
    std::error_code ec;
    if (!std::filesystem::exists(dir, ec)) return;
    const auto now = std::filesystem::file_time_type::clock::now();
    constexpr auto kMaxAge = std::chrono::hours(2);

    for (auto it = std::filesystem::directory_iterator(dir, ec);
         !ec && it != std::filesystem::directory_iterator();
         it.increment(ec)) {
        std::error_code itemEc;
        const auto mtime = it->last_write_time(itemEc);
        if (itemEc || !(now > mtime && (now - mtime) > kMaxAge)) continue;
        const std::wstring name = it->path().filename().wstring();
        if (it->is_regular_file(itemEc) && !itemEc && name.rfind(L"Tools3000_Pin_", 0) == 0) {
            std::filesystem::remove(it->path(), itemEc);
        } else if (it->is_directory(itemEc) && !itemEc && name.rfind(L"n_", 0) == 0) {
            std::filesystem::remove_all(it->path(), itemEc);
        }
    }
}

} // namespace detail

/// 贴图 OLE 拖出静态工具入口
class PinOleDragDrop {
public:
    /// 准备用于拖拽的本地文件路径：
    /// 若 preferredExistingFile 指向已存在的有效文件（例如 GIF 动图源文件），零拷贝直接复用；
    /// 否则无损编码为 PNG 写入 %TEMP%\Tools3000\DragOut\Tools3000_Pin_<timestamp>_<seq>.png
    static std::wstring writeTempPinDragFile(const cv::Mat& bgrOrBgraImage,
                                             std::wstring_view preferredExistingFile = {},
                                             std::string_view preferredNoteUtf8 = {}) {
        if (!preferredExistingFile.empty()) {
            std::error_code ec;
            const std::filesystem::path existingPath(preferredExistingFile);
            if (std::filesystem::exists(existingPath, ec) &&
                std::filesystem::is_regular_file(existingPath, ec)) {
                auto canonical = std::filesystem::weakly_canonical(existingPath, ec);
                return ec ? existingPath.wstring() : canonical.wstring();
            }
        }

        if (bgrOrBgraImage.empty()) {
            return {};
        }

        std::error_code ec;
        std::filesystem::path tempRoot = std::filesystem::temp_directory_path(ec);
        if (ec || tempRoot.empty()) {
            wchar_t tmpBuf[MAX_PATH]{};
            const DWORD len = ::GetTempPathW(MAX_PATH, tmpBuf);
            if (len == 0 || len >= MAX_PATH) {
                return {};
            }
            tempRoot = std::filesystem::path(tmpBuf);
        }

        const std::filesystem::path dragDir = tempRoot / L"Tools3000" / L"DragOut";
        std::filesystem::create_directories(dragDir, ec);
        if (ec) {
            return {};
        }

        // 惰性清理超过 2 小时的历史临时拖拽图片与备注子目录，防止磁盘堆积
        detail::cleanupExpiredDragOutFiles(dragDir);

        static std::atomic<uint64_t> s_seq{0};
        const uint64_t seq = s_seq.fetch_add(1, std::memory_order_relaxed) + 1u;
        const auto nowMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                               std::chrono::system_clock::now().time_since_epoch())
                               .count();

        std::filesystem::path fullPath;
        const std::string safeNote = PinFileNamingPolicy::sanitizeNoteForFilename(preferredNoteUtf8);
        if (!safeNote.empty()) {
            // 有备注时落盘至独立序列子目录 %TEMP%\Tools3000\DragOut\n_<ts>_<seq>\<备注>.png，
            // 让拖入微信/QQ/资源管理器/浏览器的文件名保持纯粹备注名且永不撞名覆盖！
            const std::filesystem::path subDir =
                dragDir / (L"n_" + std::to_wstring(nowMs) + L"_" + std::to_wstring(seq));
            std::filesystem::create_directories(subDir, ec);
            if (!ec) {
                fullPath = subDir / (tools3000::core::WinUtils::utf8ToWstring(safeNote) + L".png");
            }
        }
        if (fullPath.empty()) {
            const std::wstring fileName =
                L"Tools3000_Pin_" + std::to_wstring(nowMs) + L"_" + std::to_wstring(seq) + L".png";
            fullPath = dragDir / fileName;
        }

        std::vector<uint8_t> pngBytes;
        try {
            if (!cv::imencode(".png", bgrOrBgraImage, pngBytes) || pngBytes.empty()) {
                return {};
            }
        } catch (...) {
            return {};
        }

        const std::wstring fullPathW = fullPath.wstring();
        if (!detail::writeAllBytesToFileW(fullPathW, pngBytes)) {
            return {};
        }
        return fullPathW;
    }

    /// 发起原生 Windows OLE 文件拖拽会话（拖入微信/QQ/浏览器/资源管理器等）
    /// 返回 true 表示目标成功接受了拖拽投递
    static bool startImageFileDrag(const cv::Mat& image,
                                   std::wstring_view existingFilePath = {},
                                   std::string_view preferredNoteUtf8 = {}) {
        const std::wstring filePath = writeTempPinDragFile(image, existingFilePath, preferredNoteUtf8);
        if (filePath.empty()) {
            return false;
        }

        detail::ScopedOleInit ole;
        if (!ole.ready()) {
            return false;
        }

        Microsoft::WRL::ComPtr<IDataObject> dataObj;
        dataObj.Attach(new PinFileDataObject(filePath));

        Microsoft::WRL::ComPtr<IDropSource> dropSource;
        dropSource.Attach(new PinDropSource());

        DWORD effect = DROPEFFECT_NONE;
        const HRESULT hr = ::DoDragDrop(dataObj.Get(), dropSource.Get(), DROPEFFECT_COPY, &effect);
        return (hr == DRAGDROP_S_DROP) && (effect != DROPEFFECT_NONE);
    }
};

/// 命名空间级便捷自由函数转发
inline std::wstring writeTempPinDragFile(const cv::Mat& bgrOrBgraImage,
                                         std::wstring_view preferredExistingFile = {},
                                         std::string_view preferredNoteUtf8 = {}) {
    return PinOleDragDrop::writeTempPinDragFile(bgrOrBgraImage, preferredExistingFile, preferredNoteUtf8);
}

inline bool startImageFileDrag(const cv::Mat& image,
                               std::wstring_view existingFilePath = {},
                               std::string_view preferredNoteUtf8 = {}) {
    return PinOleDragDrop::startImageFileDrag(image, existingFilePath, preferredNoteUtf8);
}

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINOLEDRAGDROP_H
