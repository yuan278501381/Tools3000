// ─────────────────────────────────────────────────────────────────────────────
// WinUtils.cpp — Windows API 通用基础封装实现
//   包含：UTF-8/UTF-16 编解码与消毒截断、Base64、剪贴板操作、选区/QuickLook 焦点感知、
//   系统语言/版本探测、应急输入自愈与 Unicode 键入。
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/WinUtils.h"
#include "core/utils/WinUtilsInternal.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/logger/Logger.h"

#include <windows.h>
#include <shellapi.h>
#include <wincrypt.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <shldisp.h>
#include <exdisp.h>
#include <gdiplus.h>
#include <wrl/client.h>
#include <UIAutomation.h>
#include <algorithm>
#include <atomic>
#include <cctype>
#include <cwctype>
#include <chrono>
#include <mutex>
#include <string_view>
#include <system_error>
#include <thread>
#include <vector>

#pragma comment(lib, "gdiplus.lib")

namespace tools3000::core {

namespace winutils_detail {

bool ensureGdiplusStarted() noexcept {
    struct GdiplusProcessGuard {
        ULONG_PTR token = 0;
        bool initialized = false;
        GdiplusProcessGuard() noexcept {
            Gdiplus::GdiplusStartupInput input;
            if (Gdiplus::GdiplusStartup(&token, &input, nullptr) == Gdiplus::Ok) {
                initialized = true;
            }
        }
    };
    static const GdiplusProcessGuard s_guard;
    return s_guard.initialized;
}

}  // namespace winutils_detail

using winutils_detail::ensureGdiplusStarted;

std::string WinUtils::wstringToUtf8(const std::wstring& wstr) {
    if (wstr.empty()) return {};
    int size = WideCharToMultiByte(CP_UTF8, 0, wstr.c_str(), static_cast<int>(wstr.size()), nullptr, 0, nullptr, nullptr);
    std::string result(size, '\0');
    WideCharToMultiByte(CP_UTF8, 0, wstr.c_str(), static_cast<int>(wstr.size()), result.data(), size, nullptr, nullptr);
    return result;
}

std::wstring WinUtils::utf8ToWstring(const std::string& str) {
    if (str.empty()) return {};
    int size = MultiByteToWideChar(CP_UTF8, 0, str.c_str(), static_cast<int>(str.size()), nullptr, 0);
    std::wstring result(size, L'\0');
    MultiByteToWideChar(CP_UTF8, 0, str.c_str(), static_cast<int>(str.size()), result.data(), size);
    return result;
}

std::string WinUtils::pathToUtf8(const std::filesystem::path& path) {
    return wstringToUtf8(path.wstring());
}

std::filesystem::path WinUtils::utf8ToPath(std::string_view utf8Path) {
    if (utf8Path.empty()) return {};
    return std::filesystem::path(utf8ToWstring(std::string(utf8Path)));
}

std::string WinUtils::base64Encode(const std::vector<uint8_t>& data) {
    if (data.empty()) return "";
    DWORD len = 0;
    CryptBinaryToStringA(data.data(), static_cast<DWORD>(data.size()), CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF, nullptr, &len);
    if (len == 0) return "";
    std::string result(len, '\0');
    CryptBinaryToStringA(data.data(), static_cast<DWORD>(data.size()), CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF, result.data(), &len);
    if (!result.empty() && result.back() == '\0') {
        result.pop_back();
    }
    return result;
}

std::string WinUtils::toLower(std::string str) {
    std::transform(str.begin(), str.end(), str.begin(),
        [](unsigned char c){ return static_cast<char>(std::tolower(c)); });
    return str;
}

std::wstring WinUtils::toLower(std::wstring str) {
    if (!str.empty()) {
        CharLowerBuffW(str.data(), static_cast<DWORD>(str.size()));
    }
    return str;
}

constexpr int kClipboardOpenWriteMaxRetries = 20;
constexpr int kClipboardOpenReadMaxRetries = 16;
constexpr DWORD kClipboardOpenRetryDelayMs = 10;

namespace {

std::recursive_timed_mutex& processClipboardMutex() noexcept {
    static auto* mtx = new std::recursive_timed_mutex();
    return *mtx;
}

}  // namespace

ProcessClipboardGuard::ProcessClipboardGuard() noexcept {
    try {
        processClipboardMutex().lock();
        m_locked = true;
    } catch (...) {
        m_locked = false;
    }
}

ProcessClipboardGuard::ProcessClipboardGuard(int timeoutMs) noexcept {
    try {
        if (timeoutMs <= 0) {
            m_locked = processClipboardMutex().try_lock();
        } else {
            m_locked = processClipboardMutex().try_lock_for(std::chrono::milliseconds(timeoutMs));
        }
    } catch (...) {
        m_locked = false;
    }
}

ProcessClipboardGuard::~ProcessClipboardGuard() noexcept {
    unlock();
}

ProcessClipboardGuard::ProcessClipboardGuard(ProcessClipboardGuard&& other) noexcept
    : m_locked(other.m_locked) {
    other.m_locked = false;
}

ProcessClipboardGuard& ProcessClipboardGuard::operator=(ProcessClipboardGuard&& other) noexcept {
    if (this != &other) {
        unlock();
        m_locked = other.m_locked;
        other.m_locked = false;
    }
    return *this;
}

bool ProcessClipboardGuard::ownsLock() const noexcept {
    return m_locked;
}

ProcessClipboardGuard::operator bool() const noexcept {
    return m_locked;
}

void ProcessClipboardGuard::unlock() noexcept {
    if (m_locked) {
        m_locked = false;
        processClipboardMutex().unlock();
    }
}

ProcessClipboardGuard::ProcessClipboardGuard(DeferredTag) noexcept
    : m_locked(false) {}

ScopedClipboardSession::ScopedClipboardSession() noexcept
    : m_procGuard(ProcessClipboardGuard::DeferredTag{}) {}

ScopedClipboardSession::~ScopedClipboardSession() noexcept {
    close();
}

ScopedClipboardSession::ScopedClipboardSession(ScopedClipboardSession&& other) noexcept
    : m_procGuard(std::move(other.m_procGuard)),
      m_osOpened(other.m_osOpened),
      m_lastError(other.m_lastError) {
    other.m_osOpened = false;
    other.m_lastError = 0;
}

ScopedClipboardSession& ScopedClipboardSession::operator=(ScopedClipboardSession&& other) noexcept {
    if (this != &other) {
        close();
        m_procGuard = std::move(other.m_procGuard);
        m_osOpened = other.m_osOpened;
        m_lastError = other.m_lastError;
        other.m_osOpened = false;
        other.m_lastError = 0;
    }
    return *this;
}

bool ScopedClipboardSession::open(HWND ownerHwnd,
                                  int maxAttempts,
                                  DWORD retryDelayMs,
                                  int processLockTimeoutMs,
                                  bool verifyEnumOpen) noexcept {
    close();
    const int attempts = (std::max)(1, maxAttempts);
    for (int attempt = 0; attempt < attempts; ++attempt) {
        ProcessClipboardGuard guard = (processLockTimeoutMs < 0)
            ? ProcessClipboardGuard()
            : ProcessClipboardGuard(processLockTimeoutMs);
        if (guard.ownsLock()) {
            if (::OpenClipboard(ownerHwnd) != FALSE) {
                if (verifyEnumOpen) {
                    ::SetLastError(0);
                    const UINT probeFmt = ::EnumClipboardFormats(0);
                    if (probeFmt == 0 && ::GetLastError() == ERROR_CLIPBOARD_NOT_OPEN) {
                        ::CloseClipboard();
                        guard.unlock();
                        m_lastError = ERROR_CLIPBOARD_NOT_OPEN;
                        if (attempt + 1 < attempts && retryDelayMs > 0) {
                            ::Sleep(retryDelayMs);
                        }
                        continue;
                    }
                }
                m_procGuard = std::move(guard);
                m_osOpened = true;
                m_lastError = 0;
                return true;
            }
            m_lastError = ::GetLastError();
        } else {
            m_lastError = ERROR_BUSY;
            if (processLockTimeoutMs == 0) {
                return false;
            }
        }
        if (attempt + 1 < attempts && retryDelayMs > 0) {
            ::Sleep(retryDelayMs);
        }
    }
    return false;
}

void ScopedClipboardSession::close() noexcept {
    if (m_osOpened) {
        ::CloseClipboard();
        m_osOpened = false;
    }
    m_procGuard.unlock();
}

bool ScopedClipboardSession::isOpen() const noexcept {
    return m_osOpened;
}

ScopedClipboardSession::operator bool() const noexcept {
    return m_osOpened;
}

DWORD ScopedClipboardSession::lastError() const noexcept {
    return m_lastError;
}

bool WinUtils::copyToClipboard(const std::wstring& wtext, HWND owner) {
    if (wtext.empty()) return false;

    // EmptyClipboard assigns ownership to the HWND passed to OpenClipboard.
    // Passing nullptr leaves the clipboard without an owner and makes the
    // following SetClipboardData call fail, so provide a short-lived
    // message-only window when the caller has no suitable UI window.
    HWND temporaryOwner = nullptr;
    if (!owner || !IsWindow(owner)) {
        temporaryOwner = CreateWindowExW(
            0, L"STATIC", L"Tools3000 Clipboard Owner", 0,
            0, 0, 0, 0, HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
        owner = temporaryOwner;
    }
    if (!owner) return false;
    struct TemporaryOwnerGuard {
        HWND hwnd;
        ~TemporaryOwnerGuard() { if (hwnd) DestroyWindow(hwnd); }
    } temporaryOwnerGuard{temporaryOwner};

    // 剪贴板可能被其他进程瞬时独占（如剪贴板管理器、Windows 剪贴板历史、Office、RDP），进行有界重试
    ScopedClipboardSession clipSession;
    if (!clipSession.open(owner, kClipboardOpenWriteMaxRetries, kClipboardOpenRetryDelayMs)) return false;

    if (!EmptyClipboard()) return false;
    const size_t byteCount = (wtext.length() + 1) * sizeof(wchar_t);
    HGLOBAL hMem = GlobalAlloc(GMEM_MOVEABLE, byteCount);
    if (!hMem) return false;

    void* dest = GlobalLock(hMem);
    if (!dest) {
        GlobalFree(hMem);
        return false;
    }
    memcpy(dest, wtext.c_str(), byteCount);
    GlobalUnlock(hMem);

    if (!SetClipboardData(CF_UNICODETEXT, hMem)) {
        GlobalFree(hMem);
        return false;
    }
    return true;
}

bool WinUtils::copyToClipboard(const std::string& text, HWND owner) {
    return copyToClipboard(utf8ToWstring(text), owner);
}

std::string WinUtils::getClipboardText() {
    ScopedClipboardSession clipSession;
    if (!clipSession.open(nullptr, kClipboardOpenReadMaxRetries, kClipboardOpenRetryDelayMs)) {
        return {};
    }
    HANDLE hData = GetClipboardData(CF_UNICODETEXT);
    if (hData) {
        const SIZE_T maxChars = GlobalSize(hData) / sizeof(wchar_t);
        auto* pszText = (maxChars > 0) ? static_cast<const wchar_t*>(GlobalLock(hData)) : nullptr;
        if (pszText) {
            const size_t safeLen = wcsnlen(pszText, maxChars);
            std::wstring safeWide(pszText, safeLen);
            GlobalUnlock(hData);
            return wstringToUtf8(safeWide);
        }
    }
    return {};
}

bool WinUtils::copyFileToClipboard(const std::wstring& filePath, HWND owner) {
    if (filePath.empty()) return false;
    DWORD attrs = GetFileAttributesW(filePath.c_str());
    if (attrs == INVALID_FILE_ATTRIBUTES) return false;

    size_t charCount = filePath.size() + 2;
    size_t totalBytes = sizeof(DROPFILES) + charCount * sizeof(wchar_t);
    HGLOBAL hGlobal = GlobalAlloc(GHND | GMEM_SHARE, totalBytes);
    if (!hGlobal) return false;

    auto* drop = static_cast<DROPFILES*>(GlobalLock(hGlobal));
    if (!drop) {
        GlobalFree(hGlobal);
        return false;
    }
    drop->pFiles = sizeof(DROPFILES);
    drop->fWide = TRUE;
    wchar_t* dest = reinterpret_cast<wchar_t*>(reinterpret_cast<char*>(drop) + sizeof(DROPFILES));
    memcpy(dest, filePath.c_str(), filePath.size() * sizeof(wchar_t));
    dest[filePath.size()] = L'\0';
    dest[filePath.size() + 1] = L'\0';
    GlobalUnlock(hGlobal);

    HWND temporaryOwner = nullptr;
    if (!owner || !IsWindow(owner)) {
        temporaryOwner = CreateWindowExW(
            0, L"STATIC", L"Tools3000 Clipboard Owner", 0,
            0, 0, 0, 0, HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
        owner = temporaryOwner;
    }
    if (!owner) {
        GlobalFree(hGlobal);
        return false;
    }
    struct TemporaryOwnerGuard {
        HWND hwnd;
        ~TemporaryOwnerGuard() { if (hwnd) DestroyWindow(hwnd); }
    } temporaryOwnerGuard{temporaryOwner};

    ScopedClipboardSession clipSession;
    if (!clipSession.open(owner, kClipboardOpenWriteMaxRetries, kClipboardOpenRetryDelayMs)) {
        GlobalFree(hGlobal);
        return false;
    }

    if (!EmptyClipboard()) {
        GlobalFree(hGlobal);
        return false;
    }
    if (!SetClipboardData(CF_HDROP, hGlobal)) {
        GlobalFree(hGlobal);
        return false;
    }
    return true;
}

bool WinUtils::copyGifToClipboard(const std::wstring& filePath, HWND owner) {
    if (filePath.empty()) return false;
    DWORD attrs = GetFileAttributesW(filePath.c_str());
    if (attrs == INVALID_FILE_ATTRIBUTES) return false;

    // 1. 准备标准 CF_HDROP 拖拽文件路径
    size_t charCount = filePath.size() + 2;
    size_t dropBytes = sizeof(DROPFILES) + charCount * sizeof(wchar_t);
    HGLOBAL hDropGlobal = GlobalAlloc(GHND | GMEM_SHARE, dropBytes);
    if (!hDropGlobal) return false;

    auto* drop = static_cast<DROPFILES*>(GlobalLock(hDropGlobal));
    if (!drop) {
        GlobalFree(hDropGlobal);
        return false;
    }
    drop->pFiles = sizeof(DROPFILES);
    drop->fWide = TRUE;
    wchar_t* dest = reinterpret_cast<wchar_t*>(reinterpret_cast<char*>(drop) + sizeof(DROPFILES));
    memcpy(dest, filePath.c_str(), filePath.size() * sizeof(wchar_t));
    dest[filePath.size()] = L'\0';
    dest[filePath.size() + 1] = L'\0';
    GlobalUnlock(hDropGlobal);

    // 2. 准备二进制 GIF 格式数据 (供高级 IM / 浏览器等直接读取原生动图流)
    HGLOBAL hGifGlobal = nullptr;
    UINT formatGif = RegisterClipboardFormatW(L"GIF");
    HANDLE hFile = CreateFileW(filePath.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
                               OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (hFile != INVALID_HANDLE_VALUE) {
        DWORD fileSize = GetFileSize(hFile, nullptr);
        if (fileSize > 0 && fileSize < 50 * 1024 * 1024) {
            hGifGlobal = GlobalAlloc(GMEM_MOVEABLE, fileSize);
            if (hGifGlobal) {
                void* gifBuf = GlobalLock(hGifGlobal);
                if (gifBuf) {
                    DWORD bytesRead = 0;
                    ReadFile(hFile, gifBuf, fileSize, &bytesRead, nullptr);
                    GlobalUnlock(hGifGlobal);
                } else {
                    GlobalFree(hGifGlobal);
                    hGifGlobal = nullptr;
                }
            }
        }
        CloseHandle(hFile);
    }

    // 3. 准备首帧标准底向上 (Bottom-Up) CF_DIB
    // 微信在 Windows 上粘贴时：检测到包含图像 DIB 且附带指向 .gif 文件的 CF_HDROP，
    // 会直接作为动态 GIF 动图在聊天会话中以可循环播放的富媒体发送，而不是静态图或普通文件。
    HGLOBAL hDibGlobal = nullptr;
    if (ensureGdiplusStarted()) {
        Gdiplus::Bitmap gifBmp(filePath.c_str());
        if (gifBmp.GetLastStatus() == Gdiplus::Ok && gifBmp.GetWidth() > 0 && gifBmp.GetHeight() > 0) {
            int width = static_cast<int>(gifBmp.GetWidth());
            int height = static_cast<int>(gifBmp.GetHeight());
            Gdiplus::Rect gdiRect(0, 0, width, height);
            Gdiplus::BitmapData bmpData{};
            if (gifBmp.LockBits(&gdiRect, Gdiplus::ImageLockModeRead, PixelFormat24bppRGB, &bmpData) == Gdiplus::Ok) {
                BITMAPINFOHEADER bi{};
                bi.biSize = sizeof(bi);
                bi.biWidth = width;
                bi.biHeight = height; // 正数 = 规范底向上 (Bottom-Up DIB)
                bi.biPlanes = 1;
                bi.biBitCount = 24;
                bi.biCompression = BI_RGB;
                int rowBytes = width * 3;
                int stride = (rowBytes + 3) & ~3;
                bi.biSizeImage = stride * height;

                size_t totalBytes = sizeof(BITMAPINFOHEADER) + bi.biSizeImage;
                hDibGlobal = GlobalAlloc(GMEM_MOVEABLE, totalBytes);
                if (hDibGlobal) {
                    auto* pMem = static_cast<uint8_t*>(GlobalLock(hDibGlobal));
                    if (pMem) {
                        memcpy(pMem, &bi, sizeof(bi));
                        uint8_t* pPixels = pMem + sizeof(bi);
                        const auto* srcPtr = static_cast<const uint8_t*>(bmpData.Scan0);
                        for (int y = 0; y < height; ++y) {
                            int srcY = height - 1 - y;
                            memcpy(pPixels + y * stride, srcPtr + srcY * bmpData.Stride, rowBytes);
                        }
                        GlobalUnlock(hDibGlobal);
                    } else {
                        GlobalFree(hDibGlobal);
                        hDibGlobal = nullptr;
                    }
                }
                gifBmp.UnlockBits(&bmpData);
            }
        }
    }

    // 4. 打开剪贴板并同时写入所有复合格式（提供临时 HWND_MESSAGE 宿主确保 EmptyClipboard 持有有效所有者）
    HWND temporaryOwner = nullptr;
    if (!owner || !IsWindow(owner)) {
        temporaryOwner = CreateWindowExW(
            0, L"STATIC", L"Tools3000 Clipboard Owner", 0,
            0, 0, 0, 0, HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
        owner = temporaryOwner;
    }
    if (!owner) {
        if (hDropGlobal) GlobalFree(hDropGlobal);
        if (hGifGlobal) GlobalFree(hGifGlobal);
        if (hDibGlobal) GlobalFree(hDibGlobal);
        return false;
    }
    struct TemporaryOwnerGuard {
        HWND hwnd;
        ~TemporaryOwnerGuard() { if (hwnd) DestroyWindow(hwnd); }
    } temporaryOwnerGuard{temporaryOwner};

    ScopedClipboardSession clipSession;
    if (!clipSession.open(owner, kClipboardOpenWriteMaxRetries, kClipboardOpenRetryDelayMs)) {
        if (hDropGlobal) GlobalFree(hDropGlobal);
        if (hGifGlobal) GlobalFree(hGifGlobal);
        if (hDibGlobal) GlobalFree(hDibGlobal);
        return false;
    }

    if (!EmptyClipboard()) {
        if (hDropGlobal) GlobalFree(hDropGlobal);
        if (hGifGlobal) GlobalFree(hGifGlobal);
        if (hDibGlobal) GlobalFree(hDibGlobal);
        return false;
    }

    bool anySet = false;
    if (hDropGlobal) {
        if (SetClipboardData(CF_HDROP, hDropGlobal)) {
            anySet = true;
        } else {
            GlobalFree(hDropGlobal);
        }
    }
    if (formatGif != 0 && hGifGlobal) {
        if (SetClipboardData(formatGif, hGifGlobal)) {
            anySet = true;
        } else {
            GlobalFree(hGifGlobal);
        }
    } else if (hGifGlobal) {
        GlobalFree(hGifGlobal);
    }
    if (hDibGlobal) {
        if (SetClipboardData(CF_DIB, hDibGlobal)) {
            anySet = true;
        } else {
            GlobalFree(hDibGlobal);
        }
    }

    return anySet;
}

bool WinUtils::isSystemLanguageChinese() {
    LANGID langId = GetUserDefaultUILanguage();
    return PRIMARYLANGID(langId) == LANG_CHINESE;
}

namespace {

bool equalsInsensitiveW(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (std::towlower(a[i]) != std::towlower(b[i])) return false;
    }
    return true;
}

bool containsInsensitiveW(std::wstring_view hay, std::wstring_view needle) noexcept {
    if (needle.empty() || hay.size() < needle.size()) return false;
    for (size_t i = 0; i + needle.size() <= hay.size(); ++i) {
        bool match = true;
        for (size_t j = 0; j < needle.size(); ++j) {
            if (std::towlower(hay[i + j]) != std::towlower(needle[j])) {
                match = false;
                break;
            }
        }
        if (match) return true;
    }
    return false;
}

bool isWindowClassEqual(HWND hwnd, std::wstring_view expected) noexcept {
    if (!hwnd) return false;
    wchar_t cls[128]{};
    const int len = GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls)));
    if (len <= 0) return false;
    return equalsInsensitiveW(std::wstring_view(cls, static_cast<size_t>(len)), expected);
}

bool isInlineEditControlClass(std::wstring_view cls) noexcept {
    return equalsInsensitiveW(cls, L"Edit") ||
           equalsInsensitiveW(cls, L"RichEditD2DPT") ||
           equalsInsensitiveW(cls, L"RichEdit20W") ||
           equalsInsensitiveW(cls, L"RichEdit20A") ||
           equalsInsensitiveW(cls, L"RichEdit50W") ||
           containsInsensitiveW(cls, L"InplaceEdit");
}

bool isInsideShellDefView(HWND child, HWND stopRoot) noexcept {
    int depth = 0;
    for (HWND cur = child; cur && depth < 24; cur = GetParent(cur), ++depth) {
        if (isWindowClassEqual(cur, L"SHELLDLL_DefView")) {
            return true;
        }
        if (cur == stopRoot) {
            break;
        }
    }
    return false;
}

bool isWindowInRootTree(HWND candidate, HWND primaryRoot, HWND secondaryRoot = nullptr) noexcept {
    if (!candidate) return true;
    if (!IsWindow(candidate)) return false;
    HWND candRoot = GetAncestor(candidate, GA_ROOT);
    if (!candRoot) candRoot = candidate;
    if (candRoot == primaryRoot || candidate == primaryRoot) {
        return true;
    }
    if (secondaryRoot && (candRoot == secondaryRoot || candidate == secondaryRoot)) {
        return true;
    }
    return false;
}

HWND findDesktopShellDefView(HWND foregroundWnd) noexcept {
    if (foregroundWnd && IsWindow(foregroundWnd)) {
        // 1. 直接子级 SHELLDLL_DefView（标准 Progman 或承载桌面的 WorkerW 一步命中）
        if (HWND defView = FindWindowExW(foregroundWnd, nullptr, L"SHELLDLL_DefView", nullptr)) {
            return defView;
        }
        // 2. 兼容 Win11 新版 Progman -> WorkerW -> SHELLDLL_DefView 嵌套拓扑
        int childWorkers = 0;
        for (HWND childWorker = FindWindowExW(foregroundWnd, nullptr, L"WorkerW", nullptr);
             childWorker != nullptr && childWorkers < 16;
             childWorker = FindWindowExW(foregroundWnd, childWorker, L"WorkerW", nullptr), ++childWorkers) {
            if (HWND defView = FindWindowExW(childWorker, nullptr, L"SHELLDLL_DefView", nullptr)) {
                return defView;
            }
        }
    }

    // 3. 当 foregroundWnd 为兄弟 WorkerW 时回查 Progman 下的 SHELLDLL_DefView
    if (HWND progman = FindWindowW(L"Progman", nullptr); progman && progman != foregroundWnd) {
        if (HWND defView = FindWindowExW(progman, nullptr, L"SHELLDLL_DefView", nullptr)) {
            return defView;
        }
        int progmanWorkers = 0;
        for (HWND childWorker = FindWindowExW(progman, nullptr, L"WorkerW", nullptr);
             childWorker != nullptr && progmanWorkers < 16;
             childWorker = FindWindowExW(progman, childWorker, L"WorkerW", nullptr), ++progmanWorkers) {
            if (HWND defView = FindWindowExW(childWorker, nullptr, L"SHELLDLL_DefView", nullptr)) {
                return defView;
            }
        }
    }

    // 4. 枚举顶层兄弟 WorkerW 查找承载桌面 SHELLDLL_DefView 的宿主（壁纸切层/Win11 多桌面场景，有界保护）
    int topWorkers = 0;
    for (HWND worker = FindWindowExW(nullptr, nullptr, L"WorkerW", nullptr);
         worker != nullptr && topWorkers < 64;
         worker = FindWindowExW(nullptr, worker, L"WorkerW", nullptr), ++topWorkers) {
        if (worker == foregroundWnd) continue;
        if (HWND defView = FindWindowExW(worker, nullptr, L"SHELLDLL_DefView", nullptr)) {
            return defView;
        }
    }
    return nullptr;
}

HWND findActiveExplorerTabHwnd(HWND explorerRoot) noexcept {
    if (!explorerRoot || !IsWindow(explorerRoot)) return nullptr;

    // 1. 优先沿当前焦点控件向上回溯所属 ShellTabWindowClass（Win11 23H2/24H2 多标签页最精准）
    DWORD tid = GetWindowThreadProcessId(explorerRoot, nullptr);
    GUITHREADINFO gti{};
    gti.cbSize = sizeof(gti);
    if (tid != 0 && GetGUIThreadInfo(tid, &gti) && gti.hwndFocus) {
        for (HWND cur = gti.hwndFocus; cur && cur != explorerRoot; cur = GetParent(cur)) {
            wchar_t cls[128]{};
            if (GetClassNameW(cur, cls, 128) > 0 && _wcsicmp(cls, L"ShellTabWindowClass") == 0) {
                return cur;
            }
        }
    }

    // 2. 次选遍历直接子窗口寻找可见的 ShellTabWindowClass（避免命中后台隐藏标签页）
    HWND fallbackFirst = nullptr;
    for (HWND tab = FindWindowExW(explorerRoot, nullptr, L"ShellTabWindowClass", nullptr);
         tab != nullptr;
         tab = FindWindowExW(explorerRoot, tab, L"ShellTabWindowClass", nullptr)) {
        if (!fallbackFirst) fallbackFirst = tab;
        if (IsWindowVisible(tab)) {
            return tab;
        }
    }
    return fallbackFirst;
}

bool checkExplorerShellViewFocus(HWND foregroundWnd, bool& outIsExplorer, bool& outIsDesktop) noexcept {
    outIsExplorer = false;
    outIsDesktop = false;
    if (!foregroundWnd || !IsWindow(foregroundWnd)) return false;

    HWND fgRoot = GetAncestor(foregroundWnd, GA_ROOT);
    if (!fgRoot) fgRoot = foregroundWnd;

    wchar_t className[256] = {0};
    const int rootClassLen = GetClassNameW(fgRoot, className, static_cast<int>(std::size(className)));
    if (rootClassLen <= 0) return false;
    const std::wstring_view cls(className, static_cast<size_t>(rootClassLen));

    outIsExplorer = (cls == L"CabinetWClass" || cls == L"ExploreWClass");
    outIsDesktop = (cls == L"Progman" || cls == L"WorkerW");
    if (!outIsExplorer && !outIsDesktop) {
        return false;
    }

    constexpr DWORD kMenuFlags = GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE;
    WinUtils::QuickLookFocusSnapshot snap{};
    snap.isExplorer = outIsExplorer;
    snap.isDesktop = outIsDesktop;

    HWND desktopDefView = nullptr;
    HWND desktopHostRoot = nullptr;
    if (outIsDesktop) {
        desktopDefView = findDesktopShellDefView(fgRoot);
        if (desktopDefView) {
            desktopHostRoot = GetAncestor(desktopDefView, GA_ROOT);
            if (!desktopHostRoot) desktopHostRoot = desktopDefView;
        }
    }

    auto readClassBuf = [](HWND hwnd, wchar_t (&buf)[256]) noexcept -> std::wstring_view {
        if (!hwnd || !IsWindow(hwnd)) return {};
        const int n = GetClassNameW(hwnd, buf, static_cast<int>(std::size(buf)));
        return n > 0 ? std::wstring_view(buf, static_cast<size_t>(n)) : std::wstring_view{};
    };
    auto isExplorerFocusInView = [fgRoot](HWND focusHwnd, std::wstring_view focusCls) noexcept -> bool {
        if (!focusHwnd || focusHwnd == fgRoot || equalsInsensitiveW(focusCls, L"ShellTabWindowClass")) {
            return true;
        }
        return isInsideShellDefView(focusHwnd, fgRoot);
    };

    // 1. 检查真实系统前台输入线程（idThread = 0）：防止 Win11 Build 26300 桌面/TSF 独立输入线程下 Caret/IME/候选窗穿透
    wchar_t globalFocusClassBuf[256]{};
    GUITHREADINFO globalGti{};
    globalGti.cbSize = sizeof(globalGti);
    if (GetGUIThreadInfo(0, &globalGti)) {
        snap.hasGlobalInfo = true;
        snap.globalHasCaret = (globalGti.hwndCaret != nullptr);
        snap.globalInMenuMode = (globalGti.flags & kMenuFlags) != 0;
        snap.globalActiveInForegroundTree = isWindowInRootTree(globalGti.hwndActive, fgRoot, desktopHostRoot);
        snap.globalFocusInForegroundTree = isWindowInRootTree(globalGti.hwndFocus, fgRoot, desktopHostRoot);
        snap.globalFocusClass = readClassBuf(globalGti.hwndFocus, globalFocusClassBuf);
        if (outIsExplorer) {
            snap.globalFocusInsideShellView = isExplorerFocusInView(globalGti.hwndFocus, snap.globalFocusClass);
        }
    }

    // 2. 检查前台窗口所属 GUI 线程（兼容 Caret / 菜单态 / 文本输入控件 / Explorer 焦点域）
    wchar_t threadFocusClassBuf[256]{};
    const DWORD fgThreadId = GetWindowThreadProcessId(fgRoot, nullptr);
    GUITHREADINFO fgGti{};
    fgGti.cbSize = sizeof(fgGti);
    if (fgThreadId != 0 && GetGUIThreadInfo(fgThreadId, &fgGti)) {
        snap.hasThreadInfo = true;
        snap.threadHasCaret = (fgGti.hwndCaret != nullptr);
        snap.threadInMenuMode = (fgGti.flags & kMenuFlags) != 0;
        snap.threadFocusClass = readClassBuf(fgGti.hwndFocus, threadFocusClassBuf);
        if (outIsExplorer) {
            snap.threadFocusInsideShellView = isExplorerFocusInView(fgGti.hwndFocus, snap.threadFocusClass);
        }
    }

    if (outIsDesktop && desktopDefView) {
        const DWORD defViewTid = GetWindowThreadProcessId(desktopDefView, nullptr);
        if (defViewTid != 0 && defViewTid != fgThreadId) {
            GUITHREADINFO dvGti{};
            dvGti.cbSize = sizeof(dvGti);
            if (GetGUIThreadInfo(defViewTid, &dvGti)) {
                if (dvGti.hwndCaret != nullptr || (dvGti.flags & kMenuFlags) != 0) {
                    return false;
                }
                wchar_t dvFocusClassBuf[256]{};
                const auto dvFocusClass = readClassBuf(dvGti.hwndFocus, dvFocusClassBuf);
                if (!dvFocusClass.empty() && WinUtils::isQuickLookTextInputOrImeClass(dvFocusClass)) {
                    return false;
                }
            }
        }
    }

    if (!WinUtils::evaluateExplorerQuickLookReadiness(snap)) {
        return false;
    }

    // 3. 兜底检测行内重命名可见 Edit 子窗（纯 Win32 内核属性读取，0 跨进程 SendMessage）
    if (outIsDesktop && desktopDefView) {
        if (WinUtils::hasVisibleShellViewInlineEdit(desktopDefView, /*requireShellDefViewAncestor=*/false)) {
            return false;
        }
    } else if (outIsExplorer) {
        HWND activeTab = findActiveExplorerTabHwnd(fgRoot);
        HWND scanRoot = activeTab ? activeTab : fgRoot;
        if (WinUtils::hasVisibleShellViewInlineEdit(scanRoot, /*requireShellDefViewAncestor=*/true)) {
            return false;
        }
    }

    return true;
}

std::optional<std::wstring> extractSelectedPathFromFolderView(IFolderView* fv) {
    if (!fv) return std::nullopt;

    auto resolveShellItemPath = [](IShellItem* item) -> std::optional<std::wstring> {
        if (!item) return std::nullopt;
        PWSTR pszPath = nullptr;
        if (FAILED(item->GetDisplayName(SIGDN_FILESYSPATH, &pszPath)) || !pszPath) {
            return std::nullopt;
        }
        std::wstring resolved(pszPath);
        CoTaskMemFree(pszPath);
        if (resolved.empty()) return std::nullopt;
        const bool isUnc = resolved.size() >= 2 && resolved[0] == L'\\' && resolved[1] == L'\\';
        if (isUnc) return resolved;
        std::error_code ec;
        if (std::filesystem::exists(resolved, ec)) {
            return resolved;
        }
        return std::nullopt;
    };

    // 1. 首选 IFolderView2::GetSelection：原生支持 Win11 图库(Gallery)/主页(Home)/库(Libraries)/搜索结果及超长路径
    Microsoft::WRL::ComPtr<IFolderView2> fv2;
    if (SUCCEEDED(fv->QueryInterface(IID_PPV_ARGS(&fv2))) && fv2) {
        Microsoft::WRL::ComPtr<IShellItemArray> items;
        if (SUCCEEDED(fv2->GetSelection(FALSE, &items)) && items) {
            DWORD selCount = 0;
            if (SUCCEEDED(items->GetCount(&selCount)) && selCount > 0) {
                Microsoft::WRL::ComPtr<IShellItem> firstItem;
                if (SUCCEEDED(items->GetItemAt(0, &firstItem)) && firstItem) {
                    if (auto path = resolveShellItemPath(firstItem.Get())) {
                        return path;
                    }
                }
            }
        }
    }

    // 2. 次选 IFolderView::Items(SVGIO_SELECTION, IShellItemArray)
    {
        Microsoft::WRL::ComPtr<IShellItemArray> items;
        if (SUCCEEDED(fv->Items(SVGIO_SELECTION, IID_PPV_ARGS(&items))) && items) {
            DWORD selCount = 0;
            if (SUCCEEDED(items->GetCount(&selCount)) && selCount > 0) {
                Microsoft::WRL::ComPtr<IShellItem> firstItem;
                if (SUCCEEDED(items->GetItemAt(0, &firstItem)) && firstItem) {
                    if (auto path = resolveShellItemPath(firstItem.Get())) {
                        return path;
                    }
                }
            }
        }
    }

    // 3. 兜底仅在存在显式选中数 (>0) 时结合焦点项解析，防止点击空白取消选中后误预览首项
    int selectedCount = 0;
    if (FAILED(fv->ItemCount(SVGIO_SELECTION, &selectedCount)) || selectedCount <= 0) {
        return std::nullopt;
    }

    int focusIndex = -1;
    if (FAILED(fv->GetFocusedItem(&focusIndex)) || focusIndex < 0) {
        if (FAILED(fv->GetSelectionMarkedItem(&focusIndex)) || focusIndex < 0) {
            return std::nullopt;
        }
    }

    Microsoft::WRL::ComPtr<IShellFolder> shellFolder;
    if (SUCCEEDED(fv->GetFolder(IID_PPV_ARGS(&shellFolder))) && shellFolder) {
        PITEMID_CHILD pidlItem = nullptr;
        if (SUCCEEDED(fv->Item(focusIndex, &pidlItem)) && pidlItem) {
            Microsoft::WRL::ComPtr<IShellItem> item;
            const HRESULT itemHr = SHCreateItemWithParent(
                nullptr, shellFolder.Get(), pidlItem, IID_PPV_ARGS(&item));
            CoTaskMemFree(pidlItem);
            if (SUCCEEDED(itemHr) && item) {
                if (auto path = resolveShellItemPath(item.Get())) {
                    return path;
                }
            }
        }
    }
    return std::nullopt;
}

} // namespace

bool WinUtils::isQuickLookTextInputOrImeClass(std::wstring_view className) noexcept {
    if (className.empty()) return false;

    if (equalsInsensitiveW(className, L"Edit") ||
        equalsInsensitiveW(className, L"TEdit") ||
        equalsInsensitiveW(className, L"TMemo") ||
        equalsInsensitiveW(className, L"TInplaceEdit") ||
        equalsInsensitiveW(className, L"TComboBox") ||
        equalsInsensitiveW(className, L"ComboBox") ||
        equalsInsensitiveW(className, L"ComboBoxEx32") ||
        equalsInsensitiveW(className, L"AutoSuggestBox") ||
        equalsInsensitiveW(className, L"SearchEditBoxWrapperClass") ||
        equalsInsensitiveW(className, L"RichEditD2DPT") ||
        equalsInsensitiveW(className, L"RichEdit20W") ||
        equalsInsensitiveW(className, L"RichEdit20A") ||
        equalsInsensitiveW(className, L"RichEdit50W") ||
        equalsInsensitiveW(className, L"Windows.UI.Input.InputSite.WindowClass") ||
        equalsInsensitiveW(className, L"Microsoft.UI.Content.DesktopChildSiteBridge") ||
        equalsInsensitiveW(className, L"IME") ||
        equalsInsensitiveW(className, L"Default IME") ||
        equalsInsensitiveW(className, L"MSCTFIME UI") ||
        equalsInsensitiveW(className, L"CiceroUIWndFrame") ||
        equalsInsensitiveW(className, L"SoPY_Comp") ||
        equalsInsensitiveW(className, L"SoPY_Status") ||
        equalsInsensitiveW(className, L"Weasel")) {
        return true;
    }

    return containsInsensitiveW(className, L"RichEdit") ||
           containsInsensitiveW(className, L"TextBox") ||
           containsInsensitiveW(className, L"ComboBox") ||
           containsInsensitiveW(className, L"SearchBox") ||
           containsInsensitiveW(className, L"InputSite") ||
           containsInsensitiveW(className, L"DesktopChildSiteBridge") ||
           containsInsensitiveW(className, L"InplaceEdit") ||
           containsInsensitiveW(className, L"MSCTFIME") ||
           containsInsensitiveW(className, L"CiceroUIWnd") ||
           containsInsensitiveW(className, L"SoPY_") ||
           containsInsensitiveW(className, L"Sogou_") ||
           containsInsensitiveW(className, L"WeType") ||
           containsInsensitiveW(className, L"BaiduIME") ||
           containsInsensitiveW(className, L"QQPY") ||
           containsInsensitiveW(className, L"QQPinyin") ||
           containsInsensitiveW(className, L"iFlyIME") ||
           containsInsensitiveW(className, L"WeaselPanel") ||
           containsInsensitiveW(className, L"WeaselCandidate") ||
           containsInsensitiveW(className, L"CandidateWnd") ||
           containsInsensitiveW(className, L"CandidateWindow") ||
           containsInsensitiveW(className, L"CompositionWnd") ||
           containsInsensitiveW(className, L"CompositionWindow");
}

bool WinUtils::evaluateExplorerQuickLookReadiness(const QuickLookFocusSnapshot& snapshot) noexcept {
    if (!snapshot.isExplorer && !snapshot.isDesktop) {
        return false;
    }
    if (snapshot.hasVisibleInlineEdit) {
        return false;
    }
    if (snapshot.hasGlobalInfo) {
        if (snapshot.globalHasCaret || snapshot.globalInMenuMode) {
            return false;
        }
        if (!snapshot.globalActiveInForegroundTree || !snapshot.globalFocusInForegroundTree) {
            return false;
        }
        if (!snapshot.globalFocusClass.empty() &&
            isQuickLookTextInputOrImeClass(snapshot.globalFocusClass)) {
            return false;
        }
        if (snapshot.isExplorer && !snapshot.globalFocusInsideShellView) {
            return false;
        }
    }
    if (snapshot.hasThreadInfo) {
        if (snapshot.threadHasCaret || snapshot.threadInMenuMode) {
            return false;
        }
        if (!snapshot.threadFocusClass.empty() &&
            isQuickLookTextInputOrImeClass(snapshot.threadFocusClass)) {
            return false;
        }
        if (snapshot.isExplorer && !snapshot.threadFocusInsideShellView) {
            return false;
        }
    }
    return true;
}

bool WinUtils::hasVisibleShellViewInlineEdit(HWND containerRoot, bool requireShellDefViewAncestor) noexcept {
    if (!containerRoot || !IsWindow(containerRoot)) {
        return false;
    }

    // 快速直达路径：直接查 SysListView32 下的可见 Edit 子窗（桌面重命名 O(1) 命中）
    if (!requireShellDefViewAncestor || isWindowClassEqual(containerRoot, L"SHELLDLL_DefView")) {
        int listViews = 0;
        for (HWND lv = FindWindowExW(containerRoot, nullptr, L"SysListView32", nullptr);
             lv != nullptr && listViews < 8;
             lv = FindWindowExW(containerRoot, lv, L"SysListView32", nullptr), ++listViews) {
            int edits = 0;
            for (HWND edit = FindWindowExW(lv, nullptr, L"Edit", nullptr);
                 edit != nullptr && edits < 8;
                 edit = FindWindowExW(lv, edit, L"Edit", nullptr), ++edits) {
                if (IsWindowVisible(edit)) {
                    return true;
                }
            }
        }
    }

    struct EnumState {
        HWND root = nullptr;
        bool requireShellDefView = true;
        int visited = 0;
        bool found = false;

        static BOOL CALLBACK enumChildProc(HWND child, LPARAM lParam) {
            constexpr int kMaxVisitedChildren = 256;
            auto* st = reinterpret_cast<EnumState*>(lParam);
            if (!st || st->found || ++st->visited > kMaxVisitedChildren) {
                return FALSE;
            }
            if (!IsWindowVisible(child)) {
                return TRUE;
            }
            wchar_t cls[64]{};
            const int len = GetClassNameW(child, cls, static_cast<int>(std::size(cls)));
            if (len <= 0) {
                return TRUE;
            }
            if (!isInlineEditControlClass(std::wstring_view(cls, static_cast<size_t>(len)))) {
                return TRUE;
            }
            if (!st->requireShellDefView || isInsideShellDefView(child, st->root)) {
                st->found = true;
                return FALSE;
            }
            return TRUE;
        }
    } state{containerRoot, requireShellDefViewAncestor, 0, false};

    EnumChildWindows(containerRoot, &EnumState::enumChildProc, reinterpret_cast<LPARAM>(&state));

    return state.found;
}

bool WinUtils::isExplorerWindowReadyForQuickLook(HWND foregroundWnd) noexcept {
    bool isExplorer = false;
    bool isDesktop = false;
    return checkExplorerShellViewFocus(foregroundWnd, isExplorer, isDesktop);
}

bool WinUtils::isForegroundExplorerReadyForQuickLook() {
    return isExplorerWindowReadyForQuickLook(GetForegroundWindow());
}

std::optional<std::wstring> WinUtils::getSelectedExplorerFile() {
    HWND foregroundWnd = GetForegroundWindow();
    bool isExplorer = false;
    bool isDesktop = false;
    if (!checkExplorerShellViewFocus(foregroundWnd, isExplorer, isDesktop)) {
        return std::nullopt;
    }

    struct ScopedComApartment {
        HRESULT hr = E_FAIL;
        ScopedComApartment() noexcept {
            hr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        }
        ~ScopedComApartment() noexcept {
            if (SUCCEEDED(hr)) {
                CoUninitialize();
            }
        }
    } comGuard;

    Microsoft::WRL::ComPtr<IShellWindows> shellWindows;
    HRESULT hr = CoCreateInstance(CLSID_ShellWindows, nullptr, CLSCTX_ALL, IID_PPV_ARGS(&shellWindows));
    if (FAILED(hr) || !shellWindows) return std::nullopt;

    // 桌面窗口专属路径：IShellWindows::Item() 不包含桌面，必须走 FindWindowSW(SWC_DESKTOP)
    if (isDesktop) {
        VARIANT vEmpty;
        VariantInit(&vEmpty);
        long lhwnd = 0;
        Microsoft::WRL::ComPtr<IDispatch> desktopDisp;
        hr = shellWindows->FindWindowSW(&vEmpty, &vEmpty, SWC_DESKTOP, &lhwnd, SWFO_NEEDDISPATCH, &desktopDisp);
        if (SUCCEEDED(hr) && desktopDisp) {
            Microsoft::WRL::ComPtr<IServiceProvider> sp;
            Microsoft::WRL::ComPtr<IShellBrowser> sb;
            Microsoft::WRL::ComPtr<IShellView> sv;
            Microsoft::WRL::ComPtr<IFolderView> fv;
            if (SUCCEEDED(desktopDisp.As(&sp)) && sp &&
                SUCCEEDED(sp->QueryService(SID_STopLevelBrowser, IID_PPV_ARGS(&sb))) && sb &&
                SUCCEEDED(sb->QueryActiveShellView(&sv)) && sv &&
                SUCCEEDED(sv.As(&fv)) && fv) {
                return extractSelectedPathFromFolderView(fv.Get());
            }
        }
        return std::nullopt;
    }

    const HWND activeTab = findActiveExplorerTabHwnd(foregroundWnd);

    long count = 0;
    shellWindows->get_Count(&count);

    std::optional<std::wstring> fallbackSameWindowResult;
    for (long i = 0; i < count; ++i) {
        VARIANT vi;
        VariantInit(&vi);
        vi.vt = VT_I4;
        vi.lVal = i;
        Microsoft::WRL::ComPtr<IDispatch> disp;
        HRESULT itemHr = shellWindows->Item(vi, &disp);
        VariantClear(&vi);
        if (FAILED(itemHr) || !disp) continue;

        Microsoft::WRL::ComPtr<IWebBrowserApp> app;
        if (FAILED(disp.As(&app)) || !app) continue;

        HWND hwnd = nullptr;
        app->get_HWND(reinterpret_cast<SHANDLE_PTR*>(&hwnd));
        if (!hwnd) continue;

        if (hwnd != foregroundWnd && !IsChild(hwnd, foregroundWnd) && !IsChild(foregroundWnd, hwnd)) {
            continue;
        }

        Microsoft::WRL::ComPtr<IServiceProvider> sp;
        if (FAILED(disp.As(&sp)) || !sp) continue;

        Microsoft::WRL::ComPtr<IShellBrowser> sb;
        if (FAILED(sp->QueryService(SID_STopLevelBrowser, IID_PPV_ARGS(&sb))) || !sb) continue;

        HWND browserHwnd = nullptr;
        (void)sb->GetWindow(&browserHwnd);
        const bool exactTabMatch = (!activeTab) || (browserHwnd == activeTab);
        const bool sameTopWindow = (browserHwnd == foregroundWnd || !browserHwnd);
        if (!exactTabMatch && !sameTopWindow) {
            continue;
        }

        Microsoft::WRL::ComPtr<IShellView> sv;
        if (FAILED(sb->QueryActiveShellView(&sv)) || !sv) continue;

        Microsoft::WRL::ComPtr<IFolderView> fv;
        if (FAILED(sv.As(&fv)) || !fv) continue;

        auto selected = extractSelectedPathFromFolderView(fv.Get());
        if (selected.has_value()) {
            if (exactTabMatch) {
                return selected;
            }
            if (!fallbackSameWindowResult.has_value()) {
                fallbackSameWindowResult = std::move(selected);
            }
        }
    }

    return fallbackSameWindowResult;
}

bool WinUtils::isAutomatedTestEnvironment() {
    auto envEquals = [](const wchar_t* name, const wchar_t* expected) -> bool {
        wchar_t buf[32]{};
        const DWORD len = GetEnvironmentVariableW(name, buf, static_cast<DWORD>(std::size(buf)));
        if (len == 0 || len >= std::size(buf)) {
            return false;
        }
        return _wcsicmp(buf, expected) == 0;
    };
    return envEquals(L"TOOLS3000_TEST_MODE", L"1") ||
           envEquals(L"CI", L"true") ||
           envEquals(L"GITHUB_ACTIONS", L"true");
}

bool WinUtils::shouldSuppressGlobalCtrlCForTesting(
    bool isAutomatedTestEnv,
    DWORD foregroundPid,
    DWORD currentPid,
    const wchar_t* foregroundClassName) {
    if (!isAutomatedTestEnv) {
        return false;
    }
    // 自动化测试 / CI 环境下严禁向外部进程窗口（尤其是 GitHub Actions Runner 控制台）发送 OS 全局 Ctrl+C
    if (foregroundPid == 0 || foregroundPid != currentPid) {
        return true;
    }
    if (foregroundClassName && foregroundClassName[0] != L'\0') {
        if (_wcsicmp(foregroundClassName, L"ConsoleWindowClass") == 0 ||
            _wcsicmp(foregroundClassName, L"PseudoConsoleWindow") == 0 ||
            _wcsicmp(foregroundClassName, L"CASCADIA_HOSTING_WINDOW_CLASS") == 0) {
            return true;
        }
    }
    return false;
}

namespace {

struct SelectionClipboardSlot {
    UINT format = 0;
    std::vector<uint8_t> data;
};

UINT cfSelectionExcludeMonitor() noexcept {
    static const UINT id = RegisterClipboardFormatW(L"ExcludeClipboardContentFromMonitorProcessing");
    return id;
}

UINT cfSelectionCanIncludeInHistory() noexcept {
    static const UINT id = RegisterClipboardFormatW(L"CanIncludeInClipboardHistory");
    return id;
}

UINT cfSelectionViewerIgnore() noexcept {
    static const UINT id = RegisterClipboardFormatW(L"Clipboard Viewer Ignore");
    return id;
}

bool isSafeSelectionClipboardFormat(UINT fmt) noexcept {
    if (fmt == CF_BITMAP || fmt == CF_ENHMETAFILE || fmt == CF_METAFILEPICT ||
        fmt == CF_PALETTE || fmt == CF_OWNERDISPLAY) {
        return false;
    }
    if (fmt == cfSelectionExcludeMonitor() ||
        fmt == cfSelectionCanIncludeInHistory() ||
        fmt == cfSelectionViewerIgnore()) {
        return false;
    }
    return true;
}

void attachSelectionSilentClipboardMarkers() noexcept {
    if (const UINT f1 = cfSelectionExcludeMonitor()) {
        if (HGLOBAL h = GlobalAlloc(GMEM_MOVEABLE, sizeof(DWORD))) {
            if (auto* p = static_cast<DWORD*>(GlobalLock(h))) {
                *p = 0;
                GlobalUnlock(h);
                if (!SetClipboardData(f1, h)) GlobalFree(h);
            } else {
                GlobalFree(h);
            }
        }
    }
    if (const UINT f2 = cfSelectionCanIncludeInHistory()) {
        if (HGLOBAL h = GlobalAlloc(GMEM_MOVEABLE, sizeof(DWORD))) {
            if (auto* p = static_cast<DWORD*>(GlobalLock(h))) {
                *p = 0;
                GlobalUnlock(h);
                if (!SetClipboardData(f2, h)) GlobalFree(h);
            } else {
                GlobalFree(h);
            }
        }
    }
    if (const UINT f3 = cfSelectionViewerIgnore()) {
        if (HGLOBAL h = GlobalAlloc(GMEM_MOVEABLE, 2)) {
            if (auto* p = static_cast<char*>(GlobalLock(h))) {
                p[0] = 0;
                p[1] = 0;
                GlobalUnlock(h);
                if (!SetClipboardData(f3, h)) GlobalFree(h);
            } else {
                GlobalFree(h);
            }
        }
    }
}

std::vector<SelectionClipboardSlot> snapshotClipboardForSelection() noexcept {
    std::vector<SelectionClipboardSlot> slots;
    ScopedClipboardSession clipSession;
    if (!clipSession.open(nullptr, 8, 8)) return slots;
    constexpr size_t kMaxFormatBytes = 8u * 1024u * 1024u;
    UINT fmt = 0;
    while ((fmt = EnumClipboardFormats(fmt)) != 0) {
        if (!isSafeSelectionClipboardFormat(fmt)) continue;
        HANDLE h = GetClipboardData(fmt);
        if (!h) continue;
        const SIZE_T sz = GlobalSize(h);
        if (sz == 0 || sz > kMaxFormatBytes) continue;
        if (const void* ptr = GlobalLock(h)) {
            SelectionClipboardSlot slot{};
            slot.format = fmt;
            try {
                slot.data.resize(sz);
                std::memcpy(slot.data.data(), ptr, sz);
                slots.push_back(std::move(slot));
            } catch (...) {
            }
            GlobalUnlock(h);
        }
    }
    return slots;
}

void restoreClipboardAfterSelection(const std::vector<SelectionClipboardSlot>& slots) noexcept {
    ScopedClipboardSession clipSession;
    if (!clipSession.open(nullptr, 10, 8)) return;
    EmptyClipboard();
    for (const auto& slot : slots) {
        if (slot.data.empty()) continue;
        HGLOBAL h = GlobalAlloc(GMEM_MOVEABLE, slot.data.size());
        if (!h) continue;
        if (void* dst = GlobalLock(h)) {
            std::memcpy(dst, slot.data.data(), slot.data.size());
            GlobalUnlock(h);
            if (!SetClipboardData(slot.format, h)) {
                GlobalFree(h);
            }
        } else {
            GlobalFree(h);
        }
    }
    attachSelectionSilentClipboardMarkers();
}

std::string tryCaptureSelectedTextViaUia() noexcept {
    std::string outUtf8;
    const HRESULT coHr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    const bool needUninit = (coHr == S_OK || coHr == S_FALSE);
    try {
        Microsoft::WRL::ComPtr<IUIAutomation> uia;
        if (SUCCEEDED(CoCreateInstance(CLSID_CUIAutomation, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&uia))) && uia) {
            Microsoft::WRL::ComPtr<IUIAutomationElement> focused;
            if (SUCCEEDED(uia->GetFocusedElement(&focused)) && focused) {
                Microsoft::WRL::ComPtr<IUIAutomationTextPattern> textPattern;
                Microsoft::WRL::ComPtr<IUIAutomationTextPattern2> textPattern2;
                if (SUCCEEDED(focused->GetCurrentPatternAs(UIA_TextPattern2Id, IID_PPV_ARGS(&textPattern2))) && textPattern2) {
                    textPattern = textPattern2;
                } else {
                    (void)focused->GetCurrentPatternAs(UIA_TextPatternId, IID_PPV_ARGS(&textPattern));
                }

                if (textPattern) {
                    Microsoft::WRL::ComPtr<IUIAutomationTextRangeArray> selection;
                    if (SUCCEEDED(textPattern->GetSelection(&selection)) && selection) {
                        int rangeCount = 0;
                        if (SUCCEEDED(selection->get_Length(&rangeCount)) && rangeCount > 0) {
                            std::wstring combined;
                            constexpr int kMaxCharsPerRange = 16384;
                            const int safeCount = (std::min)(rangeCount, 8);
                            for (int i = 0; i < safeCount; ++i) {
                                Microsoft::WRL::ComPtr<IUIAutomationTextRange> range;
                                if (SUCCEEDED(selection->GetElement(i, &range)) && range) {
                                    BSTR bstr = nullptr;
                                    if (SUCCEEDED(range->GetText(kMaxCharsPerRange, &bstr)) && bstr) {
                                        const UINT len = SysStringLen(bstr);
                                        if (len > 0) {
                                            if (!combined.empty()) combined.push_back(L'\n');
                                            combined.append(bstr, len);
                                        }
                                        SysFreeString(bstr);
                                    }
                                }
                            }
                            const bool hasNonWhitespace = std::any_of(combined.begin(), combined.end(), [](wchar_t ch) {
                                return !std::iswspace(ch);
                            });
                            if (hasNonWhitespace) {
                                outUtf8 = WinUtils::wstringToUtf8(combined);
                            }
                        }
                    }
                }
            }
        }
    } catch (...) {
        outUtf8.clear();
    }
    if (needUninit) {
        CoUninitialize();
    }
    return outUtf8;
}

} // namespace

bool WinUtils::isLateClipboardProcessName(std::wstring_view exeFileName) noexcept {
    if (exeFileName.empty()) {
        return false;
    }
    const size_t slashPos = exeFileName.find_last_of(L"\\/");
    std::wstring_view base = (slashPos == std::wstring_view::npos)
        ? exeFileName
        : exeFileName.substr(slashPos + 1);
    if (base.empty()) {
        return false;
    }
    static constexpr std::wstring_view kLateProcesses[] = {
        L"wechat.exe",
        L"weixin.exe",
        L"wechatappex.exe",
        L"wxwork.exe",
        L"qq.exe",
        L"tim.exe",
        L"dingtalk.exe",
        L"feishu.exe",
        L"lark.exe",
    };
    for (std::wstring_view target : kLateProcesses) {
        if (base.size() != target.size()) {
            continue;
        }
        bool equal = true;
        for (size_t i = 0; i < base.size(); ++i) {
            const wchar_t c = base[i];
            const wchar_t lower = (c >= L'A' && c <= L'Z') ? static_cast<wchar_t>(c - L'A' + L'a') : c;
            if (lower != target[i]) {
                equal = false;
                break;
            }
        }
        if (equal) {
            return true;
        }
    }
    return false;
}

std::string WinUtils::captureSelectedText() {
    if (isAutomatedTestEnvironment()) {
        const HWND fg = GetForegroundWindow();
        DWORD fgPid = 0;
        wchar_t fgClass[128]{};
        if (fg && IsWindow(fg)) {
            GetWindowThreadProcessId(fg, &fgPid);
            GetClassNameW(fg, fgClass, static_cast<int>(std::size(fgClass)));
        }
        if (shouldSuppressGlobalCtrlCForTesting(true, fgPid, GetCurrentProcessId(), fgClass)) {
            LOG_DEBUG("WinUtils::captureSelectedText: suppressed global Ctrl+C SendInput in automated test env (fgPid={})",
                      fgPid);
            return {};
        }
    }

    // 第一梯队：优先尝试 UI Automation TextPattern::GetSelection()，零剪贴板污染、零热键冲突、毫秒级直取浏览器/VS Code/Office 选区
    if (std::string uiaSelected = tryCaptureSelectedTextViaUia(); !uiaSelected.empty()) {
        LOG_DEBUG("WinUtils::captureSelectedText: captured {} bytes via UIA TextPattern", uiaSelected.size());
        return uiaSelected;
    }

    // 第二梯队：安全回退模拟 Ctrl+C（备份并还原原剪贴板 + 分离修饰键软释放与 Ctrl+C + 放宽轮询窗口）
    const auto fgProc = getForegroundProcessName();
    const bool isLateIm = fgProc.has_value() && isLateClipboardProcessName(*fgProc);
    const std::vector<SelectionClipboardSlot> savedClipboard = snapshotClipboardForSelection();
    const DWORD seqBefore = GetClipboardSequenceNumber();

    auto appendKey = [](std::vector<INPUT>& vec, WORD vk, DWORD flags) {
        INPUT in{};
        in.type = INPUT_KEYBOARD;
        in.ki.wVk = vk;
        in.ki.dwFlags = flags;
        vec.push_back(in);
    };

    // 等待热键触发修饰键及触发字母键物理松开（最长 120ms），避免目标浏览器在按键未弹起时吞掉 Ctrl+C
    for (int waitStep = 0; waitStep < 24; ++waitStep) {
        bool anyBlockingDown =
            ((GetAsyncKeyState(VK_MENU) & 0x8000) != 0) ||
            ((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) ||
            ((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) ||
            ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0);
        if (!anyBlockingDown) {
            for (int vk = 'A'; vk <= 'Z'; ++vk) {
                if ((GetAsyncKeyState(vk) & 0x8000) != 0) {
                    anyBlockingDown = true;
                    break;
                }
            }
        }
        if (!anyBlockingDown) {
            break;
        }
        Sleep(5);
    }

    // SendInput #1：若仍有冲突修饰键按住，先行独立软释放并间隔 25ms，杜绝 Alt 触发浏览器菜单栏吞掉后续 Ctrl+C
    std::vector<INPUT> releaseInputs;
    releaseInputs.reserve(10);
    const bool lAltDown = (GetAsyncKeyState(VK_LMENU) & 0x8000) != 0;
    const bool rAltDown = (GetAsyncKeyState(VK_RMENU) & 0x8000) != 0;
    const bool altDown = lAltDown || rAltDown || ((GetAsyncKeyState(VK_MENU) & 0x8000) != 0);
    if (altDown) {
        appendKey(releaseInputs, VK_F24, 0);
        appendKey(releaseInputs, VK_F24, KEYEVENTF_KEYUP);
        if (lAltDown) appendKey(releaseInputs, VK_LMENU, KEYEVENTF_KEYUP);
        if (rAltDown) appendKey(releaseInputs, VK_RMENU, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY);
        appendKey(releaseInputs, VK_MENU, KEYEVENTF_KEYUP);
    }
    if ((GetAsyncKeyState(VK_LSHIFT) & 0x8000) != 0) appendKey(releaseInputs, VK_LSHIFT, KEYEVENTF_KEYUP);
    if ((GetAsyncKeyState(VK_RSHIFT) & 0x8000) != 0) appendKey(releaseInputs, VK_RSHIFT, KEYEVENTF_KEYUP);
    if ((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) appendKey(releaseInputs, VK_SHIFT, KEYEVENTF_KEYUP);
    if ((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) appendKey(releaseInputs, VK_LWIN, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY);
    if ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0) appendKey(releaseInputs, VK_RWIN, KEYEVENTF_KEYUP | KEYEVENTF_EXTENDEDKEY);

    if (!releaseInputs.empty()) {
        SendInput(static_cast<UINT>(releaseInputs.size()), releaseInputs.data(), sizeof(INPUT));
        Sleep(25);
    }

    // SendInput #2：发送纯净 Ctrl+C
    std::vector<INPUT> copyInputs;
    copyInputs.reserve(4);
    const bool ctrlAlreadyDown = (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0;
    if (!ctrlAlreadyDown) {
        appendKey(copyInputs, VK_CONTROL, 0);
    }
    appendKey(copyInputs, 'C', 0);
    appendKey(copyInputs, 'C', KEYEVENTF_KEYUP);
    if (!ctrlAlreadyDown) {
        appendKey(copyInputs, VK_CONTROL, KEYEVENTF_KEYUP);
    }
    SendInput(static_cast<UINT>(copyInputs.size()), copyInputs.data(), sizeof(INPUT));

    // 轮询剪贴板序列号更新（普通进程 280ms，微信/企微/QQ/钉钉/飞书等异步 IM 放宽至 600ms）
    bool updated = false;
    const int maxSeqSteps = isLateIm ? 120 : 56;
    for (int step = 0; step < maxSeqSteps; ++step) {
        Sleep(5);
        if (GetClipboardSequenceNumber() != seqBefore) {
            updated = true;
            break;
        }
    }
    if (!updated) {
        return {};
    }

    std::string captured = getClipboardText();
    // 兼容微信/企微先 EmptyClipboard 或先写私有格式再补写 CF_UNICODETEXT 的分步写入场景（最多追加等待 300ms）
    if (captured.empty() && isLateIm) {
        for (int retry = 0; retry < 30; ++retry) {
            Sleep(10);
            captured = getClipboardText();
            if (!captured.empty()) {
                break;
            }
        }
    }
    // 立即无痕还原用户原始剪贴板并挂载静默旁路标记
    restoreClipboardAfterSelection(savedClipboard);
    return captured;
}

bool WinUtils::isWindows11OrNewer() noexcept {
    static const bool cached = []() noexcept {
        using RtlGetVersionFn = LONG(WINAPI*)(PRTL_OSVERSIONINFOW);
        if (HMODULE ntdll = GetModuleHandleW(L"ntdll.dll")) {
            auto fn = reinterpret_cast<RtlGetVersionFn>(GetProcAddress(ntdll, "RtlGetVersion"));
            if (fn) {
                RTL_OSVERSIONINFOW info{};
                info.dwOSVersionInfoSize = sizeof(info);
                if (fn(&info) == 0) {
                    return info.dwMajorVersion > 10 ||
                           (info.dwMajorVersion == 10 && info.dwBuildNumber >= 22000);
                }
            }
        }
        return false;
    }();
    return cached;
}

bool WinUtils::isWindows1122H2OrNewer() noexcept {
    static const bool cached = []() noexcept {
        using RtlGetVersionFn = LONG(WINAPI*)(PRTL_OSVERSIONINFOW);
        if (HMODULE ntdll = GetModuleHandleW(L"ntdll.dll")) {
            auto fn = reinterpret_cast<RtlGetVersionFn>(GetProcAddress(ntdll, "RtlGetVersion"));
            if (fn) {
                RTL_OSVERSIONINFOW info{};
                info.dwOSVersionInfoSize = sizeof(info);
                if (fn(&info) == 0) {
                    return info.dwMajorVersion > 10 ||
                           (info.dwMajorVersion == 10 && info.dwBuildNumber >= 22621);
                }
            }
        }
        return false;
    }();
    return cached;
}

void WinUtils::emergencyFlushInputState() noexcept {
    // 1. 如果当前进程任意窗口持有鼠标捕获，立即强制释放
    if (GetCapture() != nullptr) {
        ReleaseCapture();
    }
    // 2. 解除可能存在的光标区域限制
    ClipCursor(nullptr);

    // 3. 释放可能被卡住的修饰键 (Win, Ctrl, Shift, Alt)
    std::vector<INPUT> inputs;
    inputs.reserve(10);

    auto addKeyUp = [&](WORD vk, bool extended = false) {
        INPUT inp{};
        inp.type = INPUT_KEYBOARD;
        inp.ki.wVk = vk;
        inp.ki.wScan = static_cast<WORD>(MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
        inp.ki.dwFlags = KEYEVENTF_KEYUP | (extended ? KEYEVENTF_EXTENDEDKEY : 0);
        inputs.push_back(inp);
    };

    if ((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) addKeyUp(VK_LWIN, true);
    if ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0) addKeyUp(VK_RWIN, true);
    if ((GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0) addKeyUp(VK_CONTROL, false);
    if ((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) addKeyUp(VK_SHIFT, false);

    // 针对 Alt 键 (VK_MENU)：若处于逻辑按下态，绝不能单独发裸 Alt KeyUp，
    // 否则 Windows 会立即判定为单按 Alt 并触发前台窗口 (尤其是 Explorer) 激活系统菜单栏 SC_KEYMENU，
    // 从而锁死文件拖拽和 OLE DragDrop。
    // 正确方案：先行注入中立无害按键脉冲 (VK_F24 Down + Up)，彻底消除 SC_KEYMENU 判定，再安全释放 Alt。
    if ((GetAsyncKeyState(VK_MENU) & 0x8000) != 0) {
        INPUT neutralDown{};
        neutralDown.type = INPUT_KEYBOARD;
        neutralDown.ki.wVk = VK_F24;
        neutralDown.ki.dwExtraInfo = KeyboardHook::kInternalKeyboardExtraInfoTag;
        inputs.push_back(neutralDown);

        INPUT neutralUp{};
        neutralUp.type = INPUT_KEYBOARD;
        neutralUp.ki.wVk = VK_F24;
        neutralUp.ki.dwFlags = KEYEVENTF_KEYUP;
        neutralUp.ki.dwExtraInfo = KeyboardHook::kInternalKeyboardExtraInfoTag;
        inputs.push_back(neutralUp);

        addKeyUp(VK_MENU, false);
    }

    if (!inputs.empty()) {
        SendInput(static_cast<UINT>(inputs.size()), inputs.data(), sizeof(INPUT));
    }
}

namespace {

size_t utf8ValidSequenceLength(std::string_view input, size_t pos) noexcept {
    if (pos >= input.size()) return 0;
    const unsigned char b0 = static_cast<unsigned char>(input[pos]);
    if (b0 < 0x80u) return 1;
    if (b0 >= 0xC2u && b0 <= 0xDFu) {
        if (pos + 1 < input.size()) {
            const unsigned char b1 = static_cast<unsigned char>(input[pos + 1]);
            if ((b1 & 0xC0u) == 0x80u) return 2;
        }
        return 0;
    }
    if (b0 >= 0xE0u && b0 <= 0xEFu) {
        if (pos + 2 < input.size()) {
            const unsigned char b1 = static_cast<unsigned char>(input[pos + 1]);
            const unsigned char b2 = static_cast<unsigned char>(input[pos + 2]);
            if ((b1 & 0xC0u) == 0x80u && (b2 & 0xC0u) == 0x80u) {
                // 排除 overlong (E0 80..9F) 与 UTF-16 代理项 (ED A0..BF)
                if (b0 == 0xE0u && b1 < 0xA0u) return 0;
                if (b0 == 0xEDu && b1 >= 0xA0u) return 0;
                return 3;
            }
        }
        return 0;
    }
    if (b0 >= 0xF0u && b0 <= 0xF4u) {
        if (pos + 3 < input.size()) {
            const unsigned char b1 = static_cast<unsigned char>(input[pos + 1]);
            const unsigned char b2 = static_cast<unsigned char>(input[pos + 2]);
            const unsigned char b3 = static_cast<unsigned char>(input[pos + 3]);
            if ((b1 & 0xC0u) == 0x80u && (b2 & 0xC0u) == 0x80u && (b3 & 0xC0u) == 0x80u) {
                // 排除 overlong (F0 80..8F) 与超出 U+10FFFF (F4 90..BF)
                if (b0 == 0xF0u && b1 < 0x90u) return 0;
                if (b0 == 0xF4u && b1 >= 0x90u) return 0;
                return 4;
            }
        }
        return 0;
    }
    return 0;
}

}  // namespace

std::string WinUtils::sanitizeUtf8(std::string_view input) {
    if (input.empty()) return {};
    std::string out;
    out.reserve(input.size());
    size_t i = 0;
    while (i < input.size()) {
        const size_t seqLen = utf8ValidSequenceLength(input, i);
        if (seqLen > 0) {
            out.append(input.data() + i, seqLen);
            i += seqLen;
        } else {
            out.append("\xEF\xBF\xBD", 3);
            ++i;
        }
    }
    return out;
}

std::string WinUtils::truncateUtf8Head(std::string_view input, size_t maxBytes) {
    if (input.empty() || maxBytes == 0) return {};
    std::string out;
    out.reserve((std::min)(input.size(), maxBytes));
    size_t i = 0;
    while (i < input.size()) {
        const size_t seqLen = utf8ValidSequenceLength(input, i);
        if (seqLen > 0) {
            if (out.size() + seqLen > maxBytes) break;
            out.append(input.data() + i, seqLen);
            i += seqLen;
        } else {
            if (out.size() + 3 > maxBytes) break;
            out.append("\xEF\xBF\xBD", 3);
            ++i;
        }
    }
    return out;
}

std::string WinUtils::truncateUtf8Tail(std::string_view input, size_t maxBytes, bool alignToLineStart) {
    if (input.empty() || maxBytes == 0) return {};
    if (input.size() <= maxBytes) {
        return sanitizeUtf8(input);
    }
    size_t start = input.size() - maxBytes;
    // 跳过落在多字节序列中间的 UTF-8 续字节 (10xxxxxx)
    while (start < input.size() &&
           (static_cast<unsigned char>(input[start]) & 0xC0u) == 0x80u) {
        ++start;
    }
    if (alignToLineStart && start < input.size()) {
        const size_t nl = input.find('\n', start);
        if (nl != std::string_view::npos && nl + 1 < input.size()) {
            start = nl + 1;
        }
    }
    return sanitizeUtf8(input.substr(start));
}

std::vector<INPUT> WinUtils::buildUnicodeTypeInputs(std::wstring_view wtext, bool shiftEnterForNewline) {
    std::vector<INPUT> inputs;
    if (wtext.empty()) {
        return inputs;
    }
    inputs.reserve(wtext.size() * 2 + 8);

    const ULONG_PTR tag = KeyboardHook::kInternalKeyboardExtraInfoTag;
    auto pushVk = [&](WORD vk, bool keyUp) {
        INPUT inp{};
        inp.type = INPUT_KEYBOARD;
        inp.ki.wVk = vk;
        inp.ki.wScan = static_cast<WORD>(MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
        inp.ki.dwFlags = keyUp ? KEYEVENTF_KEYUP : 0;
        inp.ki.dwExtraInfo = tag;
        inputs.push_back(inp);
    };

    for (size_t i = 0; i < wtext.size(); ++i) {
        const wchar_t ch = wtext[i];
        if (ch == L'\r' || ch == L'\n') {
            if (ch == L'\r' && (i + 1) < wtext.size() && wtext[i + 1] == L'\n') {
                ++i;
            }
            if (shiftEnterForNewline) {
                pushVk(VK_SHIFT, false);
                pushVk(VK_RETURN, false);
                pushVk(VK_RETURN, true);
                pushVk(VK_SHIFT, true);
            } else {
                pushVk(VK_RETURN, false);
                pushVk(VK_RETURN, true);
            }
            continue;
        }
        if (ch == L'\t') {
            pushVk(VK_TAB, false);
            pushVk(VK_TAB, true);
            continue;
        }

        INPUT down{};
        down.type = INPUT_KEYBOARD;
        down.ki.wVk = 0;
        down.ki.wScan = static_cast<WORD>(ch);
        down.ki.dwFlags = KEYEVENTF_UNICODE;
        down.ki.dwExtraInfo = tag;

        INPUT up = down;
        up.ki.dwFlags = KEYEVENTF_UNICODE | KEYEVENTF_KEYUP;

        inputs.push_back(down);
        inputs.push_back(up);
    }

    return inputs;
}

bool WinUtils::typeUnicodeText(std::string_view utf8Text, bool shiftEnterForNewline) {
    if (utf8Text.empty()) {
        return true;
    }
    const std::wstring wtext = utf8ToWstring(std::string(utf8Text));
    if (wtext.empty()) {
        return false;
    }
    std::vector<INPUT> inputs = buildUnicodeTypeInputs(wtext, shiftEnterForNewline);
    if (inputs.empty()) {
        return true;
    }

    // 分块提交避免单次超大文本溢满目标线程输入队列；始终按偶数/成对边界切分（不劈断 Shift+Enter 与代理对）
    constexpr size_t kChunkMaxInputs = 64;
    size_t offset = 0;
    bool allSent = true;
    while (offset < inputs.size()) {
        size_t chunkEnd = (std::min)(inputs.size(), offset + kChunkMaxInputs);
        // 避免在 VK_SHIFT 按下未释放前截断 Shift+Enter 组合
        if (chunkEnd < inputs.size()) {
            int openShift = 0;
            for (size_t k = offset; k < chunkEnd; ++k) {
                if (inputs[k].ki.wVk == VK_SHIFT) {
                    openShift += ((inputs[k].ki.dwFlags & KEYEVENTF_KEYUP) == 0) ? 1 : -1;
                }
            }
            while (openShift > 0 && chunkEnd < inputs.size()) {
                if (inputs[chunkEnd].ki.wVk == VK_SHIFT) {
                    openShift += ((inputs[chunkEnd].ki.dwFlags & KEYEVENTF_KEYUP) == 0) ? 1 : -1;
                }
                ++chunkEnd;
            }
            // 避免把单字符的 DOWN/UP 劈开，以及把 UTF-16 高低代理对劈在两批之间
            if ((chunkEnd - offset) % 2 != 0 && chunkEnd < inputs.size()) {
                ++chunkEnd;
            }
            if (chunkEnd >= 2 && chunkEnd < inputs.size()) {
                const auto& lastUp = inputs[chunkEnd - 1];
                if ((lastUp.ki.dwFlags & KEYEVENTF_UNICODE) != 0 &&
                    lastUp.ki.wScan >= 0xD800 && lastUp.ki.wScan <= 0xDBFF) {
                    chunkEnd = (std::min)(inputs.size(), chunkEnd + 2);
                }
            }
        }
        const UINT batchCount = static_cast<UINT>(chunkEnd - offset);
        const UINT sent = SendInput(batchCount, inputs.data() + offset, sizeof(INPUT));
        if (sent != batchCount) {
            LOG_WARN("WinUtils::typeUnicodeText SendInput partial send: expected={}, sent={}, lastError={}",
                     batchCount, sent, GetLastError());
            allSent = false;
            break;
        }
        offset = chunkEnd;
        if (offset < inputs.size()) {
            std::this_thread::sleep_for(std::chrono::milliseconds(1));
        }
    }
    return allSent;
}

namespace {
std::atomic<bool> g_previousSessionEndedUncleanly{false};
}  // namespace

void WinUtils::setPreviousSessionEndedUncleanly(bool unclean) noexcept {
    g_previousSessionEndedUncleanly.store(unclean, std::memory_order_release);
}

bool WinUtils::previousSessionEndedUncleanly() noexcept {
    return g_previousSessionEndedUncleanly.load(std::memory_order_acquire);
}

}  // namespace tools3000::core
