// ─────────────────────────────────────────────────────────────────────────────
// WinUtilsShell.cpp — Shell 执行、Explorer 定位、高清文件图标提取与快捷方式 AUMID 同步
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/WinUtils.h"
#include "core/utils/WinUtilsInternal.h"
#include "core/utils/ArkeIntegrationClient.h"
#include "core/utils/FileManagerLauncher.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/logger/Logger.h"

#include <windows.h>
#include <shellapi.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <shldisp.h>
#include <shlwapi.h>
#include <exdisp.h>
#include <gdiplus.h>
#include <wrl/client.h>
#include <propsys.h>
#include <propkey.h>
#include <propvarutil.h>
#include <algorithm>
#include <chrono>
#include <condition_variable>
#include <memory>
#include <mutex>
#include <string_view>
#include <system_error>
#include <thread>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#pragma comment(lib, "gdiplus.lib")
#pragma comment(lib, "shlwapi.lib")

namespace tools3000::core {

using winutils_detail::ensureGdiplusStarted;
using winutils_detail::ScopedStaComGuard;
using winutils_detail::extractExeBasenameLower;
using winutils_detail::isEligibleTopLevelAppWindow;

namespace {

std::unordered_map<std::wstring, std::string>& fileTypeIconCache() {
    static std::unordered_map<std::wstring, std::string> s_cache;
    return s_cache;
}

std::mutex& fileTypeIconCacheMutex() {
    static std::mutex s_mutex;
    return s_mutex;
}

bool isDynamicInstanceIconExtension(std::wstring_view normalizedExt) noexcept {
    return normalizedExt == L"exe" ||
           normalizedExt == L"lnk" ||
           normalizedExt == L"ico" ||
           normalizedExt == L"cur" ||
           normalizedExt == L"ani" ||
           normalizedExt == L"scr" ||
           normalizedExt == L"msc" ||
           normalizedExt == L"cpl" ||
           normalizedExt == L"dll" ||
           normalizedExt == L"appref-ms" ||
           normalizedExt == L"url";
}

bool splitResourceIconLocation(const std::wstring& rawPath,
                               std::wstring& outPath,
                               int& outIndex) noexcept {
    outPath = rawPath;
    outIndex = 0;
    const size_t commaPos = rawPath.rfind(L',');
    if (commaPos == std::wstring::npos || commaPos == 0 || commaPos + 1 >= rawPath.size()) {
        return false;
    }
    const size_t slashPos = rawPath.find_last_of(L"\\/");
    if (slashPos != std::wstring::npos && commaPos < slashPos) {
        return false;
    }
    const std::wstring_view idxStr(rawPath.data() + commaPos + 1, rawPath.size() - commaPos - 1);
    size_t pos = 0;
    if (idxStr[0] == L'-' || idxStr[0] == L'+') {
        pos = 1;
        if (pos >= idxStr.size()) return false;
    }
    for (; pos < idxStr.size(); ++pos) {
        if (idxStr[pos] < L'0' || idxStr[pos] > L'9') return false;
    }
    try {
        outIndex = std::stoi(std::wstring(idxStr));
        outPath = rawPath.substr(0, commaPos);
        return true;
    } catch (...) {
        return false;
    }
}

HICON extractEmbeddedResourceIcon(const std::wstring& modulePath, int iconIndex) noexcept {
    if (modulePath.empty()) return nullptr;
    HICON hIcon = nullptr;
    UINT iconId = 0;
    const UINT extracted = PrivateExtractIconsW(
        modulePath.c_str(),
        iconIndex,
        32,
        32,
        &hIcon,
        &iconId,
        1,
        LR_DEFAULTCOLOR);
    if (extracted >= 1 && extracted != static_cast<UINT>(-1) && hIcon != nullptr) {
        return hIcon;
    }
    if (hIcon) {
        DestroyIcon(hIcon);
        hIcon = nullptr;
    }
    HICON hLarge = nullptr;
    if (ExtractIconExW(modulePath.c_str(), iconIndex, &hLarge, nullptr, 1) >= 1 && hLarge != nullptr) {
        return hLarge;
    }
    return nullptr;
}

bool resolveMscEmbeddedIconLocation(const std::wstring& mscPath,
                                    std::wstring& outDllPath,
                                    int& outIndex) {
    HANDLE hFile = CreateFileW(
        mscPath.c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL | FILE_FLAG_SEQUENTIAL_SCAN,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) {
        return false;
    }
    std::string buf(8192, '\0');
    DWORD bytesRead = 0;
    const BOOL ok = ReadFile(hFile, buf.data(), static_cast<DWORD>(buf.size()), &bytesRead, nullptr);
    CloseHandle(hFile);
    if (!ok || bytesRead == 0) {
        return false;
    }
    buf.resize(bytesRead);

    const size_t iconPos = buf.find("<Icon");
    if (iconPos == std::string::npos) {
        return false;
    }
    const size_t tagEnd = buf.find('>', iconPos);
    if (tagEnd == std::string::npos) {
        return false;
    }
    const std::string_view tag(buf.data() + iconPos, tagEnd - iconPos + 1);

    auto extractAttr = [&](std::string_view attrName) -> std::string {
        const std::string pattern = std::string(attrName) + "=\"";
        const size_t p = tag.find(pattern);
        if (p == std::string_view::npos) return {};
        const size_t valStart = p + pattern.size();
        const size_t valEnd = tag.find('"', valStart);
        if (valEnd == std::string_view::npos || valEnd <= valStart) return {};
        return std::string(tag.substr(valStart, valEnd - valStart));
    };

    const std::string fileAttr = extractAttr("File");
    if (fileAttr.empty()) {
        return false;
    }
    int parsedIdx = 0;
    const std::string idxAttr = extractAttr("Index");
    if (!idxAttr.empty()) {
        try {
            parsedIdx = std::stoi(idxAttr);
        } catch (...) {
            parsedIdx = 0;
        }
    }

    const std::wstring rawW = WinUtils::utf8ToWstring(fileAttr);
    wchar_t expanded[MAX_PATH * 2]{};
    const DWORD expLen = ExpandEnvironmentStringsW(
        rawW.c_str(), expanded, static_cast<DWORD>(std::size(expanded)));
    std::wstring resolvedPath = (expLen > 0 && expLen < std::size(expanded))
        ? std::wstring(expanded)
        : rawW;

    if (GetFileAttributesW(resolvedPath.c_str()) == INVALID_FILE_ATTRIBUTES) {
        // 兼容部分系统 .msc 内写成 "%SystemRoot%\\Windows\\system32\\..." 等非标准路径：退回 SearchPathW 查找文件名
        const std::wstring leafName = std::filesystem::path(resolvedPath).filename().wstring();
        wchar_t searched[MAX_PATH * 2]{};
        const DWORD sLen = SearchPathW(
            nullptr, leafName.c_str(), nullptr,
            static_cast<DWORD>(std::size(searched)), searched, nullptr);
        if (sLen == 0 || sLen >= std::size(searched)) {
            return false;
        }
        resolvedPath.assign(searched, sLen);
    }

    outDllPath = std::move(resolvedPath);
    outIndex = parsedIdx;
    return true;
}

bool startsWithAsciiCaseInsensitiveW(std::wstring_view text, std::wstring_view prefix) noexcept {
    if (text.size() < prefix.size()) return false;
    return _wcsnicmp(text.data(), prefix.data(), prefix.size()) == 0;
}

std::string encodeBgraBufferToPngDataUri(const BYTE* pixels, int width, int height) {
    if (!pixels || width <= 0 || height <= 0 || !ensureGdiplusStarted()) {
        return {};
    }
    Gdiplus::Bitmap gdiBmp(width, height, width * 4, PixelFormat32bppARGB, const_cast<BYTE*>(pixels));
    if (gdiBmp.GetLastStatus() != Gdiplus::Ok) {
        return {};
    }
    CLSID pngClsid{};
    UINT num = 0, size = 0;
    Gdiplus::GetImageEncodersSize(&num, &size);
    if (size > 0) {
        auto pCodecsBuf = std::make_unique<uint8_t[]>(size);
        auto* pCodecs = reinterpret_cast<Gdiplus::ImageCodecInfo*>(pCodecsBuf.get());
        if (Gdiplus::GetImageEncoders(num, size, pCodecs) == Gdiplus::Ok) {
            for (UINT j = 0; j < num; ++j) {
                if (wcscmp(pCodecs[j].MimeType, L"image/png") == 0) {
                    pngClsid = pCodecs[j].Clsid;
                    break;
                }
            }
        }
    }
    if (pngClsid == CLSID{}) {
        return {};
    }
    IStream* pStream = nullptr;
    if (FAILED(CreateStreamOnHGlobal(nullptr, TRUE, &pStream)) || !pStream) {
        return {};
    }
    std::string out;
    if (gdiBmp.Save(pStream, &pngClsid, nullptr) == Gdiplus::Ok) {
        STATSTG statstg{};
        HGLOBAL hMem = nullptr;
        if (SUCCEEDED(pStream->Stat(&statstg, STATFLAG_NONAME)) &&
            statstg.cbSize.QuadPart > 0 &&
            SUCCEEDED(GetHGlobalFromStream(pStream, &hMem)) && hMem) {
            const SIZE_T allocSize = GlobalSize(hMem);
            const SIZE_T pngSize = static_cast<SIZE_T>(statstg.cbSize.QuadPart);
            if (pngSize <= allocSize) {
                const auto* pData = static_cast<const uint8_t*>(GlobalLock(hMem));
                if (pData) {
                    std::vector<uint8_t> pngBuf(pData, pData + pngSize);
                    GlobalUnlock(hMem);
                    out = "data:image/png;base64," + WinUtils::base64Encode(pngBuf);
                }
            }
        }
    }
    pStream->Release();
    return out;
}

std::string extractShellItemImageBase64(const std::wstring& parsingName) {
    if (parsingName.empty()) return {};
    Microsoft::WRL::ComPtr<IShellItem> shellItem;
    if (FAILED(SHCreateItemFromParsingName(parsingName.c_str(), nullptr, IID_PPV_ARGS(&shellItem))) ||
        !shellItem) {
        return {};
    }
    Microsoft::WRL::ComPtr<IShellItemImageFactory> factory;
    if (FAILED(shellItem.As(&factory)) || !factory) {
        return {};
    }
    HBITMAP hBmp = nullptr;
    const SIZE targetSize{32, 32};
    HRESULT hr = factory->GetImage(targetSize, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK, &hBmp);
    if (FAILED(hr) || !hBmp) {
        hr = factory->GetImage(targetSize, SIIGBF_RESIZETOFIT, &hBmp);
    }
    if (FAILED(hr) || !hBmp) {
        return {};
    }

    std::string out;
    BITMAP bm{};
    if (GetObjectW(hBmp, sizeof(bm), &bm) && bm.bmWidth > 0 && bm.bmHeight != 0) {
        const int width = bm.bmWidth;
        const int height = bm.bmHeight < 0 ? -bm.bmHeight : bm.bmHeight;
        BITMAPINFO bi{};
        bi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bi.bmiHeader.biWidth = width;
        bi.bmiHeader.biHeight = -height;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;

        std::vector<uint32_t> pixels(static_cast<size_t>(width) * static_cast<size_t>(height), 0u);
        HDC hdcScreen = GetDC(nullptr);
        if (hdcScreen) {
            if (GetDIBits(hdcScreen, hBmp, 0, static_cast<UINT>(height),
                          pixels.data(), &bi, DIB_RGB_COLORS) > 0) {
                bool hasAlpha = false;
                for (uint32_t px : pixels) {
                    if ((px & 0xFF000000u) != 0) {
                        hasAlpha = true;
                        break;
                    }
                }
                if (!hasAlpha) {
                    for (uint32_t& px : pixels) {
                        px |= 0xFF000000u;
                    }
                }
                out = encodeBgraBufferToPngDataUri(
                    reinterpret_cast<const BYTE*>(pixels.data()), width, height);
            }
            ReleaseDC(nullptr, hdcScreen);
        }
    }
    DeleteObject(hBmp);
    return out;
}

} // namespace

void WinUtils::clearFileTypeIconCacheForTesting() {
    std::lock_guard<std::mutex> lock(fileTypeIconCacheMutex());
    fileTypeIconCache().clear();
}

size_t WinUtils::getFileTypeIconCacheSizeForTesting() {
    std::lock_guard<std::mutex> lock(fileTypeIconCacheMutex());
    return fileTypeIconCache().size();
}

std::string WinUtils::getFileTypeIconBase64(const std::wstring& extension,
                                            bool isDirectory,
                                            const std::wstring& filePath) {
    std::wstring effectiveFilePath = filePath;
    int explicitResourceIndex = 0;
    const bool hasExplicitResourceIndex =
        !isDirectory && splitResourceIconLocation(filePath, effectiveFilePath, explicitResourceIndex);
    std::wstring rawExt = extension;
    if (!isDirectory &&
        (rawExt.find(L'\\') != std::wstring::npos || rawExt.find(L'/') != std::wstring::npos)) {
        if (effectiveFilePath.empty()) {
            effectiveFilePath = rawExt;
        }
        rawExt = std::filesystem::path(rawExt).extension().wstring();
    } else if (!isDirectory && rawExt.size() > 1 && rawExt.front() != L'.') {
        const size_t lastDot = rawExt.rfind(L'.');
        if (lastDot != std::wstring::npos && lastDot > 0) {
            rawExt = rawExt.substr(lastDot);
        }
    }

    std::wstring normalizedExt = toLower(rawExt);
    if (normalizedExt.rfind(L".", 0) == 0) {
        normalizedExt = normalizedExt.substr(1);
    }
    if (normalizedExt.empty() && !isDirectory && !effectiveFilePath.empty()) {
        std::wstring extFromPath =
            toLower(std::filesystem::path(effectiveFilePath).extension().wstring());
        if (extFromPath.rfind(L".", 0) == 0) {
            extFromPath = extFromPath.substr(1);
        }
        normalizedExt = std::move(extFromPath);
    }

    const bool isShellUri = startsWithAsciiCaseInsensitiveW(effectiveFilePath, L"shell:");
    const bool hasLocalFilePath =
        !effectiveFilePath.empty() && effectiveFilePath.rfind(L"\\\\", 0) != 0;
    const bool useInstanceIcon =
        !isDirectory && hasLocalFilePath &&
        (isShellUri || hasExplicitResourceIndex || isDynamicInstanceIconExtension(normalizedExt));

    std::wstring key;
    if (isDirectory) {
        key = L"::dir::";
    } else if (useInstanceIcon) {
        std::wstring normalizedPath = toLower(effectiveFilePath);
        std::replace(normalizedPath.begin(), normalizedPath.end(), L'/', L'\\');
        key = L"path:" + normalizedPath;
        if (hasExplicitResourceIndex) {
            key += L"," + std::to_wstring(explicitResourceIndex);
        }
    } else {
        key = L"ext:" + normalizedExt;
    }

    {
        std::lock_guard<std::mutex> lock(fileTypeIconCacheMutex());
        auto& cache = fileTypeIconCache();
        auto it = cache.find(key);
        if (it != cache.end()) return it->second;
    }

    ScopedStaComGuard comGuard;
    SHFILEINFOW sfi{};
    DWORD_PTR hr = 0;

    // 0. UWP / MSIX / shell:AppsFolder 应用：通过 IShellItemImageFactory 直接提取 Windows 原生应用高清图标
    if (isShellUri) {
        std::string shellBase64 = extractShellItemImageBase64(effectiveFilePath);
        if (!shellBase64.empty()) {
            std::lock_guard<std::mutex> lock(fileTypeIconCacheMutex());
            auto& cache = fileTypeIconCache();
            if (cache.size() >= 2048) {
                cache.clear();
            }
            cache[key] = shellBase64;
            return shellBase64;
        }
    }

    // 1. 仅对自带实例级自定义图标的动态后缀（.exe/.lnk/.ico/.cur/.ani/.scr/.msc/.cpl/.dll/.appref-ms/.url）
    //    访问真实本地路径提取内嵌图标；其余所有静态后缀与普通目录 100% 走内存虚拟属性零磁盘 I/O 提取。
    if (useInstanceIcon && !isShellUri) {
        // 机械硬盘 (HDD) 并发寻道护栏 (#59)：
        // 避免多个 IPC 线程同时对同一块机械盘发起随机 SHGetFileInfoW/LNK 目标解析打满磁盘队列。
        constexpr int kMaxConcurrentHddProbes = 2;
        struct ScopedHddIconIoGate {
            bool acquired = false;
            static std::mutex& gateMutex() {
                static std::mutex m;
                return m;
            }
            static std::condition_variable& gateCv() {
                static std::condition_variable cv;
                return cv;
            }
            static int& activeCount() {
                static int count = 0;
                return count;
            }
            explicit ScopedHddIconIoGate(bool onRotationalHdd, int maxConcurrent) {
                if (!onRotationalHdd) return;
                std::unique_lock<std::mutex> lock(gateMutex());
                gateCv().wait(lock, [maxConcurrent]() { return activeCount() < maxConcurrent; });
                ++activeCount();
                acquired = true;
            }
            ~ScopedHddIconIoGate() {
                if (!acquired) return;
                {
                    std::lock_guard<std::mutex> lock(gateMutex());
                    if (activeCount() > 0) --activeCount();
                }
                gateCv().notify_one();
            }
        } hddIoGate(
            isPathOnRotationalDisk(std::filesystem::path(effectiveFilePath)),
            kMaxConcurrentHddProbes);

        const DWORD attrs = GetFileAttributesW(effectiveFilePath.c_str());
        if (attrs != INVALID_FILE_ATTRIBUTES) {
            // 1a. Windows Shell 的 SHGetFileInfoW 对所有 .cpl / .msc 文件统一返回通用扩展名占位图标，
            //     必须直接通过资源提取 (.cpl / 带索引模块) 或解析 .msc 内嵌 <Icon> 标签提取真正的 Windows 原生图标。
            if (hasExplicitResourceIndex || normalizedExt == L"cpl" || normalizedExt == L"dll") {
                sfi.hIcon = extractEmbeddedResourceIcon(effectiveFilePath, explicitResourceIndex);
                if (sfi.hIcon) {
                    hr = 1;
                }
            } else if (normalizedExt == L"msc") {
                std::wstring iconDll;
                int iconIdx = 0;
                if (resolveMscEmbeddedIconLocation(effectiveFilePath, iconDll, iconIdx)) {
                    sfi.hIcon = extractEmbeddedResourceIcon(iconDll, iconIdx);
                    if (sfi.hIcon) {
                        hr = 1;
                    }
                }
            }

            if (!hr || !sfi.hIcon) {
                hr = SHGetFileInfoW(
                    effectiveFilePath.c_str(),
                    0,
                    &sfi,
                    sizeof(sfi),
                    SHGFI_ICON | SHGFI_LARGEICON
                );
                if (!hr || !sfi.hIcon) {
                    hr = SHGetFileInfoW(
                        effectiveFilePath.c_str(),
                        0,
                        &sfi,
                        sizeof(sfi),
                        SHGFI_ICON | SHGFI_SMALLICON
                    );
                }
            }
        }
    }

    // 2. 按静态扩展名或目录属性零物理磁盘 I/O 提取 Windows 系统关联高清图标
    if (!hr || !sfi.hIcon) {
        std::wstring fakePath = isDirectory
            ? L"folder"
            : (normalizedExt.empty() ? L"dummy" : (L"dummy." + normalizedExt));
        const DWORD fakeAttrs = isDirectory ? FILE_ATTRIBUTE_DIRECTORY : FILE_ATTRIBUTE_NORMAL;
        hr = SHGetFileInfoW(
            fakePath.c_str(),
            fakeAttrs,
            &sfi,
            sizeof(sfi),
            SHGFI_USEFILEATTRIBUTES | SHGFI_ICON | SHGFI_LARGEICON
        );
        if (!hr || !sfi.hIcon) {
            hr = SHGetFileInfoW(
                fakePath.c_str(),
                fakeAttrs,
                &sfi,
                sizeof(sfi),
                SHGFI_USEFILEATTRIBUTES | SHGFI_ICON | SHGFI_SMALLICON
            );
        }
    }

    if (!hr || !sfi.hIcon) {
        SHGetFileInfoW(
            L"dummy",
            FILE_ATTRIBUTE_NORMAL,
            &sfi,
            sizeof(sfi),
            SHGFI_USEFILEATTRIBUTES | SHGFI_ICON | SHGFI_LARGEICON
        );
    }

    std::string base64;
    if (sfi.hIcon) {
        ICONINFO iconInfo{};
        if (GetIconInfo(sfi.hIcon, &iconInfo)) {
            BITMAP bm{};
            if (GetObjectW(iconInfo.hbmColor ? iconInfo.hbmColor : iconInfo.hbmMask, sizeof(bm), &bm)) {
                int width = bm.bmWidth;
                int height = iconInfo.hbmColor ? bm.bmHeight : (bm.bmHeight / 2);
                if (width <= 0 || height <= 0) {
                    width = GetSystemMetrics(SM_CXSMICON);
                    height = GetSystemMetrics(SM_CYSMICON);
                }

                HDC hdcScreen = GetDC(nullptr);
                HDC hdcMem = CreateCompatibleDC(hdcScreen);

                BITMAPINFO bi{};
                bi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
                bi.bmiHeader.biWidth = width;
                bi.bmiHeader.biHeight = -height; // Top-down
                bi.bmiHeader.biPlanes = 1;
                bi.bmiHeader.biBitCount = 32;
                bi.bmiHeader.biCompression = BI_RGB;

                void* pBits = nullptr;
                HBITMAP hDIB = CreateDIBSection(hdcMem, &bi, DIB_RGB_COLORS, &pBits, nullptr, 0);
                if (hDIB && pBits) {
                    HGDIOBJ hOldBmp = SelectObject(hdcMem, hDIB);
                    memset(pBits, 0, static_cast<size_t>(width) * static_cast<size_t>(height) * 4u);

                    // 使用 Windows 底层权威 DrawIconEx 渲染合成
                    DrawIconEx(hdcMem, 0, 0, sfi.hIcon, width, height, 0, nullptr, DI_NORMAL);

                    uint32_t* pixels = static_cast<uint32_t*>(pBits);
                    const int totalPixels = width * height;
                    bool hasValidAlpha = false;

                    for (int i = 0; i < totalPixels; ++i) {
                        if ((pixels[i] & 0xFF000000u) != 0) {
                            hasValidAlpha = true;
                            break;
                        }
                    }

                    // 如果原图标是传统的 1-bit / 24-bit 掩码图标（Alpha 全为 0），
                    // 通过单次 GetDIBits 批量读取掩码缓冲重建真实 Alpha 通道（消灭 256+ 次逐像素 GetPixel 系统调用）
                    if (!hasValidAlpha && iconInfo.hbmMask) {
                        BITMAP maskBm{};
                        const int maskHeight =
                            (GetObjectW(iconInfo.hbmMask, sizeof(maskBm), &maskBm) && maskBm.bmHeight >= height)
                                ? maskBm.bmHeight
                                : height;
                        BITMAPINFO maskBi{};
                        maskBi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
                        maskBi.bmiHeader.biWidth = width;
                        maskBi.bmiHeader.biHeight = -maskHeight; // Top-down，首部 height 行即 AND 掩码平面
                        maskBi.bmiHeader.biPlanes = 1;
                        maskBi.bmiHeader.biBitCount = 32;
                        maskBi.bmiHeader.biCompression = BI_RGB;

                        std::vector<uint32_t> maskPixels(
                            static_cast<size_t>(width) * static_cast<size_t>(maskHeight), 0u);
                        if (GetDIBits(hdcScreen, iconInfo.hbmMask, 0, static_cast<UINT>(maskHeight),
                                      maskPixels.data(), &maskBi, DIB_RGB_COLORS) > 0) {
                            for (int i = 0; i < totalPixels; ++i) {
                                if ((maskPixels[static_cast<size_t>(i)] & 0x00FFFFFFu) == 0x00FFFFFFu) {
                                    pixels[i] = 0x00000000u; // 掩码白色 = 完全透明
                                } else {
                                    pixels[i] |= 0xFF000000u; // 掩码黑色 = 完全不透明
                                }
                            }
                        }
                    }

                    // 通过进程级单例 GDI+ 导出为 32 位透明 PNG（避免多线程并发 GdiplusStartup/Shutdown 互踩）
                    if (ensureGdiplusStarted()) {
                        Gdiplus::Bitmap gdiBmp(width, height, width * 4, PixelFormat32bppARGB, static_cast<BYTE*>(pBits));
                        if (gdiBmp.GetLastStatus() == Gdiplus::Ok) {
                            CLSID pngClsid{};
                            UINT num = 0, size = 0;
                            Gdiplus::GetImageEncodersSize(&num, &size);
                            if (size > 0) {
                                auto pCodecsBuf = std::make_unique<uint8_t[]>(size);
                                auto* pCodecs = reinterpret_cast<Gdiplus::ImageCodecInfo*>(pCodecsBuf.get());
                                if (Gdiplus::GetImageEncoders(num, size, pCodecs) == Gdiplus::Ok) {
                                    for (UINT j = 0; j < num; ++j) {
                                        if (wcscmp(pCodecs[j].MimeType, L"image/png") == 0) {
                                            pngClsid = pCodecs[j].Clsid;
                                            break;
                                        }
                                    }
                                }
                            }

                            if (pngClsid != CLSID{}) {
                                IStream* pStream = nullptr;
                                if (SUCCEEDED(CreateStreamOnHGlobal(nullptr, TRUE, &pStream)) && pStream) {
                                    if (gdiBmp.Save(pStream, &pngClsid, nullptr) == Gdiplus::Ok) {
                                        STATSTG statstg{};
                                        HGLOBAL hMem = nullptr;
                                        if (SUCCEEDED(pStream->Stat(&statstg, STATFLAG_NONAME)) &&
                                            statstg.cbSize.QuadPart > 0 &&
                                            SUCCEEDED(GetHGlobalFromStream(pStream, &hMem)) && hMem) {
                                            const SIZE_T allocSize = GlobalSize(hMem);
                                            const SIZE_T streamBytes = static_cast<SIZE_T>(
                                                std::min<ULONGLONG>(statstg.cbSize.QuadPart, allocSize));
                                            const void* pData = GlobalLock(hMem);
                                            if (pData && streamBytes > 0) {
                                                std::vector<uint8_t> buffer(
                                                    static_cast<const uint8_t*>(pData),
                                                    static_cast<const uint8_t*>(pData) + streamBytes);
                                                GlobalUnlock(hMem);
                                                base64 = "data:image/png;base64," + base64Encode(buffer);
                                            } else if (pData) {
                                                GlobalUnlock(hMem);
                                            }
                                        }
                                    }
                                    pStream->Release();
                                }
                            }
                        }
                    }

                    SelectObject(hdcMem, hOldBmp);
                    DeleteObject(hDIB);
                }
                DeleteDC(hdcMem);
                ReleaseDC(nullptr, hdcScreen);
            }
            if (iconInfo.hbmColor) DeleteObject(iconInfo.hbmColor);
            if (iconInfo.hbmMask) DeleteObject(iconInfo.hbmMask);
        }
        DestroyIcon(sfi.hIcon);
    }

    {
        std::lock_guard<std::mutex> lock(fileTypeIconCacheMutex());
        auto& cache = fileTypeIconCache();
        if (cache.size() >= 4096) {
            cache.clear();
        }
        cache[key] = base64;
    }
    return base64;
}

bool WinUtils::showInExplorer(const std::wstring& filePath) {
    return openFolderAndSelectItem(filePath);
}

namespace {

std::wstring trimWhitespaceW(std::wstring_view raw) {
    const auto first = raw.find_first_not_of(L" \t\r\n");
    if (first == std::wstring_view::npos) return {};
    const auto last = raw.find_last_not_of(L" \t\r\n");
    return std::wstring(raw.substr(first, last - first + 1));
}

std::wstring stripWrappingQuotesW(std::wstring_view raw) {
    std::wstring s = trimWhitespaceW(raw);
    if (s.size() >= 2 &&
        ((s.front() == L'"' && s.back() == L'"') ||
         (s.front() == L'\'' && s.back() == L'\''))) {
        s = trimWhitespaceW(std::wstring_view(s).substr(1, s.size() - 2));
    }
    return s;
}

std::wstring queryAssocExecutableLower(const wchar_t* assocKey) noexcept {
    if (!assocKey || !*assocKey) return {};
    wchar_t buf[MAX_PATH * 2]{};
    DWORD cch = static_cast<DWORD>(std::size(buf));
    HRESULT hr = AssocQueryStringW(
        ASSOCF_NOTRUNCATE | ASSOCF_INIT_IGNOREUNKNOWN,
        ASSOCSTR_EXECUTABLE,
        assocKey,
        L"open",
        buf,
        &cch);
    if (FAILED(hr) || buf[0] == L'\0') {
        cch = static_cast<DWORD>(std::size(buf));
        hr = AssocQueryStringW(
            ASSOCF_NOTRUNCATE,
            ASSOCSTR_EXECUTABLE,
            assocKey,
            nullptr,
            buf,
            &cch);
    }
    if (SUCCEEDED(hr) && buf[0] != L'\0') {
        return extractExeBasenameLower(buf);
    }
    return {};
}

bool isCurrentProcessHoldingForeground() noexcept {
    const HWND fg = GetForegroundWindow();
    if (!fg || !IsWindow(fg)) return false;
    DWORD fgPid = 0;
    GetWindowThreadProcessId(fg, &fgPid);
    return fgPid != 0 && fgPid == GetCurrentProcessId();
}

std::unordered_set<HWND> snapshotExternalTopLevelWindows() {
    std::unordered_set<HWND> set;
    struct SnapCtx {
        DWORD selfPid = 0;
        std::unordered_set<HWND>* out = nullptr;
    } ctx{GetCurrentProcessId(), &set};

    EnumWindows([](HWND hwnd, LPARAM lParam) -> BOOL {
        auto* c = reinterpret_cast<SnapCtx*>(lParam);
        if (!isEligibleTopLevelAppWindow(hwnd)) return TRUE;
        if (WinUtils::isDesktopWindow(hwnd) || WinUtils::isTaskbarWindow(hwnd)) return TRUE;
        DWORD pid = 0;
        GetWindowThreadProcessId(hwnd, &pid);
        if (pid != 0 && pid != c->selfPid) {
            c->out->insert(hwnd);
        }
        return TRUE;
    }, reinterpret_cast<LPARAM>(&ctx));
    return set;
}

void grantForegroundPermissionForLaunch(const std::wstring& assocExeLower,
                                        bool callerOwnedForeground) noexcept {
    LockSetForegroundWindow(LSFW_UNLOCK);
    AllowSetForegroundWindow(ASFW_ANY);

    if (const HWND shellWnd = GetShellWindow()) {
        DWORD shellPid = 0;
        GetWindowThreadProcessId(shellWnd, &shellPid);
        if (shellPid != 0) {
            AllowSetForegroundWindow(shellPid);
        }
    }

    if (!assocExeLower.empty()) {
        struct GrantCtx {
            std::wstring targetBase;
            DWORD selfPid = 0;
        } ctx{assocExeLower, GetCurrentProcessId()};

        EnumWindows([](HWND hwnd, LPARAM lParam) -> BOOL {
            auto* c = reinterpret_cast<GrantCtx*>(lParam);
            if (!IsWindowVisible(hwnd)) return TRUE;
            DWORD pid = 0;
            GetWindowThreadProcessId(hwnd, &pid);
            if (pid == 0 || pid == c->selfPid) return TRUE;
            const std::wstring base = extractExeBasenameLower(WinUtils::getProcessPathFromWindow(hwnd));
            if (base == c->targetBase) {
                AllowSetForegroundWindow(pid);
            }
            return TRUE;
        }, reinterpret_cast<LPARAM>(&ctx));
    }

    // Win32 前台锁绑定在当前拥有焦点窗口的 UI 线程输入状态上；若调用来自 IPC 工作线程，
    // 同步通知 UI 主线程解锁前台激活权限，杜绝新激活窗口停留在后台闪烁。
    if (callerOwnedForeground &&
        MainThreadDispatcher::instance().isInitialized() &&
        !MainThreadDispatcher::instance().isOwnerThread()) {
        MainThreadDispatcher::instance().post([]() {
            LockSetForegroundWindow(LSFW_UNLOCK);
            AllowSetForegroundWindow(ASFW_ANY);
        });
    }
}

HWND findExternalLaunchTargetWindow(const std::unordered_set<HWND>& preExisting,
                                    const std::wstring& assocExeLower,
                                    const std::wstring& titleHintLower,
                                    bool expectCabinetFolder,
                                    bool allowExistingFallback) {
    struct FindCtx {
        const std::unordered_set<HWND>* preExisting = nullptr;
        std::wstring assocExeLower;
        std::wstring titleHintLower;
        bool expectCabinetFolder = false;
        bool allowExistingFallback = false;
        DWORD selfPid = 0;

        HWND newExactMatch = nullptr;
        HWND newAnyExternal = nullptr;
        HWND existingTitleAndExeMatch = nullptr;
        HWND existingTitleOnlyMatch = nullptr;
        HWND existingExeMatch = nullptr;
    } ctx{
        &preExisting,
        assocExeLower,
        titleHintLower,
        expectCabinetFolder,
        allowExistingFallback,
        GetCurrentProcessId()
    };

    EnumWindows([](HWND hwnd, LPARAM lParam) -> BOOL {
        auto* c = reinterpret_cast<FindCtx*>(lParam);
        if (!isEligibleTopLevelAppWindow(hwnd)) return TRUE;
        if (WinUtils::isDesktopWindow(hwnd) || WinUtils::isTaskbarWindow(hwnd)) return TRUE;

        DWORD pid = 0;
        GetWindowThreadProcessId(hwnd, &pid);
        if (pid == 0 || pid == c->selfPid) return TRUE;

        wchar_t clsBuf[96]{};
        GetClassNameW(hwnd, clsBuf, static_cast<int>(std::size(clsBuf)));
        const std::wstring_view clsView(clsBuf);
        if (clsView == L"Tools3000_ToastOverlay" ||
            clsView == L"Tools3000_ShortcutHintOverlay" ||
            clsView == L"Progman" ||
            clsView == L"WorkerW") {
            return TRUE;
        }

        const bool isNewWindow = (c->preExisting->find(hwnd) == c->preExisting->end());
        const bool isCabinet = (clsView == L"CabinetWClass" || clsView == L"ExploreWClass");

        wchar_t titleBuf[512]{};
        const int titleLen = GetWindowTextW(hwnd, titleBuf, static_cast<int>(std::size(titleBuf)));
        std::wstring lowerTitle = titleLen > 0 ? WinUtils::toLower(std::wstring(titleBuf, titleLen)) : std::wstring{};

        const bool hasTitleMatch =
            !c->titleHintLower.empty() &&
            c->titleHintLower.size() >= 2 &&
            lowerTitle.find(c->titleHintLower) != std::wstring::npos;

        bool hasExeMatch = false;
        if (c->expectCabinetFolder) {
            hasExeMatch = isCabinet;
        } else if (!c->assocExeLower.empty()) {
            const std::wstring base = extractExeBasenameLower(WinUtils::getProcessPathFromWindow(hwnd));
            hasExeMatch = (base == c->assocExeLower);
        }

        if (isNewWindow) {
            if ((hasExeMatch || hasTitleMatch) && !c->newExactMatch) {
                c->newExactMatch = hwnd;
                return FALSE; // Z 序最顶的新增精确目标窗，立即锁定
            }
            if (!c->newAnyExternal && !c->expectCabinetFolder) {
                c->newAnyExternal = hwnd;
            }
            return TRUE;
        }

        if (!c->allowExistingFallback) {
            return TRUE;
        }

        if (hasExeMatch && hasTitleMatch && !c->existingTitleAndExeMatch) {
            c->existingTitleAndExeMatch = hwnd;
        } else if (!c->expectCabinetFolder && hasTitleMatch && !c->existingTitleOnlyMatch) {
            c->existingTitleOnlyMatch = hwnd;
        } else if (hasExeMatch && !c->existingExeMatch) {
            c->existingExeMatch = hwnd;
        }
        return TRUE;
    }, reinterpret_cast<LPARAM>(&ctx));

    if (ctx.newExactMatch) return ctx.newExactMatch;
    if (ctx.existingTitleAndExeMatch) return ctx.existingTitleAndExeMatch;
    if (ctx.newAnyExternal) return ctx.newAnyExternal;
    if (ctx.existingTitleOnlyMatch) return ctx.existingTitleOnlyMatch;
    if (ctx.existingExeMatch) return ctx.existingExeMatch;
    return nullptr;
}

void spawnForegroundHandOffWatchdog(std::unordered_set<HWND> preExisting,
                                    std::wstring assocExeLower,
                                    std::wstring titleHintLower,
                                    bool expectCabinetFolder) {
    std::thread([preExisting = std::move(preExisting),
                 assocExeLower = std::move(assocExeLower),
                 titleHintLower = std::move(titleHintLower),
                 expectCabinetFolder]() {
        const DWORD selfPid = GetCurrentProcessId();
        constexpr DWORD kStepMs = 25;
        constexpr DWORD kMaxWatchMs = 650;

        for (DWORD elapsed = 0; elapsed <= kMaxWatchMs; elapsed += kStepMs) {
            const HWND fg = GetForegroundWindow();
            if (fg && IsWindow(fg) && !WinUtils::isDesktopWindow(fg) && !WinUtils::isTaskbarWindow(fg)) {
                DWORD fgPid = 0;
                GetWindowThreadProcessId(fg, &fgPid);
                if (fgPid != 0 && fgPid != selfPid) {
                    // 外部目标窗口已自然获得前台焦点，守护任务零干扰结束
                    return;
                }
            }

            // 前 75ms 优先捕获新创建的顶层窗口；75ms 后同步放开对已运行单实例窗口（如 Win11 多标签记事本、
            // VS Code、WPS、浏览器、已打开的资源管理器）的匹配拉起，彻底消除任务栏橙色闪烁！
            const bool allowExisting = (elapsed >= 75);
            const HWND candidate = findExternalLaunchTargetWindow(
                preExisting, assocExeLower, titleHintLower, expectCabinetFolder, allowExisting);
            if (candidate && IsWindow(candidate)) {
                (void)WinUtils::activateWindowForeground(candidate);
                const HWND fgAfter = GetForegroundWindow();
                DWORD afterPid = 0;
                if (fgAfter) GetWindowThreadProcessId(fgAfter, &afterPid);
                if (afterPid != 0 && afterPid != selfPid) {
                    return;
                }
            }
            Sleep(kStepMs);
        }
    }).detach();
}

}  // namespace

std::wstring WinUtils::resolveShellTargetAssociatedExe(const std::wstring& target,
                                                       const std::wstring& args) {
    (void)args;
    const std::wstring clean = stripWrappingQuotesW(target);
    if (clean.empty()) return {};

    if (startsWithAsciiCaseInsensitiveW(clean, L"http://")) {
        return queryAssocExecutableLower(L"http");
    }
    if (startsWithAsciiCaseInsensitiveW(clean, L"https://")) {
        return queryAssocExecutableLower(L"https");
    }
    if (startsWithAsciiCaseInsensitiveW(clean, L"shell:")) {
        return {};
    }

    const DWORD attrs = GetFileAttributesW(clean.c_str());
    if (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0) {
        return L"explorer.exe";
    }

    const std::filesystem::path p(clean);
    const std::wstring ext = toLower(p.extension().wstring());
    if (ext == L".exe" || ext == L".com" || ext == L".scr") {
        return extractExeBasenameLower(clean);
    }
    if (!ext.empty()) {
        if (std::wstring assoc = queryAssocExecutableLower(ext.c_str()); !assoc.empty()) {
            return assoc;
        }
    }
    // 兼容裸程序名（如 "notepad.exe" 未带路径且不在当前目录）
    if (clean.find(L'\\') == std::wstring::npos &&
        clean.find(L'/') == std::wstring::npos &&
        ext.empty()) {
        return toLower(clean) + L".exe";
    }
    return {};
}

std::wstring WinUtils::extractShellTargetTitleHint(const std::wstring& target,
                                                   const std::wstring& args) {
    std::wstring cleanTarget = stripWrappingQuotesW(target);
    if (cleanTarget.empty() ||
        startsWithAsciiCaseInsensitiveW(cleanTarget, L"http://") ||
        startsWithAsciiCaseInsensitiveW(cleanTarget, L"https://") ||
        startsWithAsciiCaseInsensitiveW(cleanTarget, L"shell:")) {
        return {};
    }

    const std::filesystem::path tp(cleanTarget);
    const std::wstring extLower = toLower(tp.extension().wstring());
    // 若直接运行 notepad.exe "D:\...\账号密码.txt"，从参数中提取被打开文档的标题提示词
    if ((extLower == L".exe" || cleanTarget.find(L'\\') == std::wstring::npos) && !args.empty()) {
        const std::wstring cleanArg = stripWrappingQuotesW(args);
        if (!cleanArg.empty() && !cleanArg.starts_with(L"-") && !cleanArg.starts_with(L"/")) {
            const std::filesystem::path ap(cleanArg);
            const std::wstring stem = ap.stem().wstring();
            if (!stem.empty()) return toLower(stem);
        }
    }

    const DWORD attrs = GetFileAttributesW(cleanTarget.c_str());
    if (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0) {
        std::wstring folderName = tp.filename().wstring();
        if (folderName.empty()) {
            folderName = tp.root_name().wstring();
        }
        return toLower(folderName);
    }

    if (extLower == L".exe" || extLower == L".lnk" || extLower == L".bat" || extLower == L".cmd") {
        return toLower(tp.stem().wstring());
    }

    const std::wstring stem = tp.stem().wstring();
    if (!stem.empty()) {
        return toLower(stem);
    }
    return toLower(tp.filename().wstring());
}

namespace {

bool launchFileManagerTarget(const std::wstring& filePath, FileManagerAction action) {
    if (filePath.empty()) return false;

    const bool callerOwnedFg = isCurrentProcessHoldingForeground();
    std::unordered_set<HWND> preExisting = callerOwnedFg
        ? snapshotExternalTopLevelWindows()
        : std::unordered_set<HWND>{};
    const std::wstring cleanPath = FileManagerLauncher::normalizeTargetPath(filePath);
    if (cleanPath.empty()) return false;

    const DWORD preAttrs = GetFileAttributesW(cleanPath.c_str());
    const bool preIsDir = (preAttrs != INVALID_FILE_ATTRIBUTES) && ((preAttrs & FILE_ATTRIBUTE_DIRECTORY) != 0);

    // 统一经 FileManagerLauncher 策略引擎求解（支持 RustyFiles / Arke / Files / DOpus / TotalCmd / 自定义模板，
    // 全程强制 SEE_MASK_FLAG_NO_UI 彻底杜绝因受损 DelegateExecute COM 类触发的「没有注册类」弹窗）
    const auto fmCfg = FileManagerLauncher::loadConfig();
    const std::wstring sysDefaultExe = FileManagerLauncher::detectSystemDefaultExePath();
    const auto detectedFms = (fmCfg.mode == "preset")
        ? FileManagerLauncher::detectInstalledManagers()
        : std::vector<DetectedFileManager>{};
    const auto launchPlan = FileManagerLauncher::resolveLaunchPlan(
        cleanPath, preIsDir, fmCfg, sysDefaultExe, detectedFms, action);

    std::wstring folderHint;
    {
        const std::filesystem::path p(cleanPath);
        if (!launchPlan.revealInParent) {
            folderHint = WinUtils::toLower(p.filename().empty() ? p.root_name().wstring() : p.filename().wstring());
        } else if (p.has_parent_path()) {
            const auto parent = p.parent_path();
            folderHint = WinUtils::toLower(parent.filename().empty() ? parent.root_name().wstring() : parent.filename().wstring());
        }
    }

    grantForegroundPermissionForLaunch(launchPlan.watchProcessName, callerOwnedFg);

    struct LocateTaskState {
        std::wstring targetPath;
        bool callerOwnedFg = false;
        std::unordered_set<HWND> preExisting;
        std::wstring folderHint;
        FileManagerLaunchPlan plan;
        std::mutex mutex;
        std::condition_variable cv;
        bool finished = false;
        bool success = false;
    };

    auto state = std::make_shared<LocateTaskState>();
    state->targetPath = cleanPath;
    state->callerOwnedFg = callerOwnedFg;
    state->preExisting = std::move(preExisting);
    state->folderHint = std::move(folderHint);
    state->plan = launchPlan;

    // 全部磁盘属性探测、第三方管理器降权拉起、COM STA 定位及无弹窗降级均封装在独立 STA 线程内执行
    std::thread staThread([state]() {
        const std::wstring& path = state->targetPath;
        bool located = false;
        std::wstring watchProc = state->plan.watchProcessName;
        bool expectCabinet = state->plan.expectCabinetFolder;

        AllowSetForegroundWindow(ASFW_ANY);

        auto shellExecSilent = [](const wchar_t* file, const wchar_t* params) -> bool {
            SHELLEXECUTEINFOW sei{};
            sei.cbSize = sizeof(sei);
            sei.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
            sei.lpVerb = L"open";
            sei.lpFile = file;
            sei.lpParameters = (params && params[0] != L'\0') ? params : nullptr;
            sei.nShow = SW_SHOWNORMAL;
            return ShellExecuteExW(&sei) != FALSE;
        };

        const DWORD attributes = GetFileAttributesW(path.c_str());
        if (attributes == INVALID_FILE_ATTRIBUTES) {
            LOG_WARN("WinUtils: openFolder target no longer exists: {}", WinUtils::wstringToUtf8(path));
        } else {
            // Tier 0: 若命中第三方文件管理器策略（如自定义命令 / 预设 / 系统默认 RustyFiles/Arke/Files），优先无弹窗直启
            if (!state->plan.useNativeShellSelect) {
                const std::filesystem::path targetFs(path);
                const std::wstring leafName = targetFs.filename().wstring();
                const std::wstring parentDir = targetFs.parent_path().wstring();
                if (ArkeIntegrationClient::shouldUseIntegrationSelect(
                        state->plan.resolvedId, state->plan.revealInParent, leafName) &&
                    !parentDir.empty()) {
                    const std::string parentUtf8 = WinUtils::wstringToUtf8(parentDir);
                    const std::vector<std::string> selectNames = {WinUtils::wstringToUtf8(leafName)};
                    auto tryArkeSelect = [&](HWND hwnd) -> bool {
                        if (!hwnd) return false;
                        if (!ArkeIntegrationClient::openFolder(hwnd, parentUtf8, selectNames, /*newTab=*/false)) {
                            return false;
                        }
                        if (IsIconic(hwnd)) {
                            ShowWindow(hwnd, SW_RESTORE);
                        }
                        SetForegroundWindow(hwnd);
                        return true;
                    };
                    HWND arkeHwnd = ArkeIntegrationClient::findMainWindow();
                    if (tryArkeSelect(arkeHwnd)) {
                        located = true;
                    } else {
                        const bool launchedDir = FileManagerLauncher::executePlanSilently(state->plan);
                        if (launchedDir) {
                            const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(1600);
                            int sendAttempts = 0;
                            while (std::chrono::steady_clock::now() < deadline && sendAttempts < 3) {
                                Sleep(50);
                                arkeHwnd = ArkeIntegrationClient::findMainWindow();
                                if (arkeHwnd) {
                                    ++sendAttempts;
                                    if (tryArkeSelect(arkeHwnd)) {
                                        break;
                                    }
                                    Sleep(80);
                                }
                            }
                            located = true;
                        }
                    }
                } else {
                    located = FileManagerLauncher::executePlanSilently(state->plan);
                }
                if (!located) {
                    // 第三方管理器拉起失败时静默安全回退到原生 Windows 资源管理器
                    watchProc = L"explorer.exe";
                    expectCabinet = true;
                }
            }

            // Tier 1 ~ Tier 3: 原生 Windows 资源管理器（全程零 UI 错误弹窗，绝不弹出「没有注册类」）
            if (!located) {
                if (!state->plan.revealInParent) {
                    const std::wstring dirArg = L"\"" + path + L"\"";
                    if (shellExecSilent(L"explorer.exe", dirArg.c_str())) {
                        located = true;
                    } else {
                        LOG_WARN("WinUtils: failed to open directory via explorer.exe, path={}", WinUtils::wstringToUtf8(path));
                    }
                } else {
                    HRESULT parseResult = E_FAIL;
                    HRESULT selectResult = E_FAIL;
                    const HRESULT comResult = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
                    PIDLIST_ABSOLUTE itemId = nullptr;
                    parseResult = SHParseDisplayName(path.c_str(), nullptr, &itemId, 0, nullptr);
                    if (SUCCEEDED(parseResult) && itemId) {
                        selectResult = SHOpenFolderAndSelectItems(itemId, 0, nullptr, 0);
                        CoTaskMemFree(itemId);
                        if (SUCCEEDED(selectResult)) {
                            located = true;
                        }
                    }
                    if (SUCCEEDED(comResult)) CoUninitialize();

                    if (!located) {
                        const std::wstring arguments = L"/select,\"" + path + L"\"";
                        if (shellExecSilent(L"explorer.exe", arguments.c_str())) {
                            located = true;
                        } else {
                            const std::filesystem::path parent = std::filesystem::path(path).parent_path();
                            if (!parent.empty()) {
                                const std::wstring parentArg = L"\"" + parent.wstring() + L"\"";
                                located = shellExecSilent(L"explorer.exe", parentArg.c_str());
                            }
                            if (!located) {
                                LOG_WARN("WinUtils: failed to locate item silently, parseHr=0x{:08X}, selectHr=0x{:08X}, path={}",
                                         static_cast<unsigned>(parseResult), static_cast<unsigned>(selectResult),
                                         WinUtils::wstringToUtf8(path));
                            }
                        }
                    }
                }
            }
        }

        if (located && state->callerOwnedFg) {
            spawnForegroundHandOffWatchdog(
                state->preExisting, watchProc, state->folderHint, expectCabinet);
        }

        {
            std::lock_guard<std::mutex> lock(state->mutex);
            state->success = located;
            state->finished = true;
        }
        state->cv.notify_all();
    });

    const bool onUiThread = MainThreadDispatcher::instance().isOwnerThread();
    const auto waitBudget = onUiThread
        ? std::chrono::milliseconds(180)
        : std::chrono::milliseconds(2500);

    bool completedInTime = false;
    bool ok = false;
    {
        std::unique_lock<std::mutex> lock(state->mutex);
        completedInTime = state->cv.wait_for(lock, waitBudget, [&state]() { return state->finished; });
        if (completedInTime) {
            ok = state->success;
        }
    }

    if (completedInTime) {
        if (staThread.joinable()) staThread.join();
        return ok;
    }

    // 慢速机械盘唤醒或离线 SMB 网络盘超时：立即脱离等待，由后台 STA 线程完成剩余定位，严禁冻结消息泵
    if (staThread.joinable()) {
        staThread.detach();
    }
    LOG_WARN("WinUtils: openFolderAndSelectItem exceeded {}ms wait budget on {} thread; detached background STA worker for {}",
             waitBudget.count(), onUiThread ? "UI" : "worker", WinUtils::wstringToUtf8(filePath));
    return true;
}

}  // namespace

bool WinUtils::openDirectory(const std::wstring& dirPath) {
    return launchFileManagerTarget(dirPath, FileManagerAction::OpenDirectory);
}

bool WinUtils::revealItemInFolder(const std::wstring& itemPath) {
    return launchFileManagerTarget(itemPath, FileManagerAction::RevealItem);
}

bool WinUtils::openFolderAndSelectItem(const std::wstring& filePath) {
    return launchFileManagerTarget(filePath, FileManagerAction::OpenOrSelectAuto);
}

namespace {

// 微软官方桌面 Explorer 降权启动协议（Raymond Chen / PowerToys Run 标配）：
// 当 Tools3000 以管理员 (High IL) 运行时，直接 ShellExecuteW 拉起 Chrome/Edge/桌面应用会让子进程继承
// 管理员令牌与 Job Object，引发已有普通权限 Chrome 单实例死锁、沙箱异常或拖放失效。
// 委托给桌面 explorer.exe (Medium IL) 的 IShellDispatch2::ShellExecute 可彻底避免高权限传染与阻塞。
bool tryShellExecuteViaDesktopExplorer(const std::wstring& target,
                                       const std::wstring& args,
                                       const std::wstring& workingDir,
                                       const std::wstring& verb,
                                       int showCmd) noexcept {
    Microsoft::WRL::ComPtr<IShellWindows> shellWindows;
    if (FAILED(CoCreateInstance(CLSID_ShellWindows, nullptr, CLSCTX_LOCAL_SERVER,
                                IID_PPV_ARGS(&shellWindows))) || !shellWindows) {
        return false;
    }

    VARIANT vEmpty{};
    VariantInit(&vEmpty);
    long hwndDesktop = 0;
    Microsoft::WRL::ComPtr<IDispatch> dispDesktop;
    if (FAILED(shellWindows->FindWindowSW(&vEmpty, &vEmpty, SWC_DESKTOP, &hwndDesktop,
                                          SWFO_NEEDDISPATCH, &dispDesktop)) || !dispDesktop) {
        return false;
    }

    // 显式将前台激活权限授予桌面 explorer.exe，确保其拉起的子进程可合法调用 SetForegroundWindow
    AllowSetForegroundWindow(ASFW_ANY);
    if (hwndDesktop != 0) {
        DWORD explorerPid = 0;
        GetWindowThreadProcessId(reinterpret_cast<HWND>(static_cast<intptr_t>(hwndDesktop)), &explorerPid);
        if (explorerPid != 0) {
            AllowSetForegroundWindow(explorerPid);
        }
    }

    Microsoft::WRL::ComPtr<IServiceProvider> serviceProvider;
    if (FAILED(dispDesktop.As(&serviceProvider)) || !serviceProvider) {
        return false;
    }

    Microsoft::WRL::ComPtr<IShellBrowser> shellBrowser;
    if (FAILED(serviceProvider->QueryService(SID_STopLevelBrowser, IID_PPV_ARGS(&shellBrowser))) ||
        !shellBrowser) {
        return false;
    }

    Microsoft::WRL::ComPtr<IShellView> shellView;
    if (FAILED(shellBrowser->QueryActiveShellView(&shellView)) || !shellView) {
        return false;
    }

    Microsoft::WRL::ComPtr<IDispatch> dispView;
    if (FAILED(shellView->GetItemObject(SVGIO_BACKGROUND, IID_PPV_ARGS(&dispView))) || !dispView) {
        return false;
    }

    Microsoft::WRL::ComPtr<IShellFolderViewDual> folderView;
    if (FAILED(dispView.As(&folderView)) || !folderView) {
        return false;
    }

    Microsoft::WRL::ComPtr<IDispatch> dispApp;
    if (FAILED(folderView->get_Application(&dispApp)) || !dispApp) {
        return false;
    }

    Microsoft::WRL::ComPtr<IShellDispatch2> shellDispatch;
    if (FAILED(dispApp.As(&shellDispatch)) || !shellDispatch) {
        return false;
    }

    BSTR bstrFile = SysAllocString(target.c_str());
    if (!bstrFile) return false;

    VARIANT vArgs{};
    VARIANT vDir{};
    VARIANT vVerb{};
    VARIANT vShow{};
    VariantInit(&vArgs);
    VariantInit(&vDir);
    VariantInit(&vVerb);
    VariantInit(&vShow);

    if (!args.empty()) {
        vArgs.vt = VT_BSTR;
        vArgs.bstrVal = SysAllocString(args.c_str());
    }
    if (!workingDir.empty()) {
        vDir.vt = VT_BSTR;
        vDir.bstrVal = SysAllocString(workingDir.c_str());
    }
    if (!verb.empty()) {
        vVerb.vt = VT_BSTR;
        vVerb.bstrVal = SysAllocString(verb.c_str());
    }
    vShow.vt = VT_I4;
    vShow.lVal = showCmd;

    const HRESULT hr = shellDispatch->ShellExecute(bstrFile, vArgs, vDir, vVerb, vShow);

    SysFreeString(bstrFile);
    VariantClear(&vArgs);
    VariantClear(&vDir);
    VariantClear(&vVerb);
    VariantClear(&vShow);
    return SUCCEEDED(hr);
}

bool launchShellTargetBoundedSta(const std::wstring& target,
                                 const std::wstring& args,
                                 const std::wstring& workingDir,
                                 const std::wstring& verb,
                                 bool preferUnelevated,
                                 bool suppressUiErrors) {
    const bool callerOwnedFg = isCurrentProcessHoldingForeground();
    const std::wstring assocExeLower = WinUtils::resolveShellTargetAssociatedExe(target, args);
    const std::wstring titleHintLower = WinUtils::extractShellTargetTitleHint(target, args);
    const DWORD targetAttrs = GetFileAttributesW(stripWrappingQuotesW(target).c_str());
    const bool isFolderTarget =
        (targetAttrs != INVALID_FILE_ATTRIBUTES && (targetAttrs & FILE_ATTRIBUTE_DIRECTORY) != 0);

    std::unordered_set<HWND> preExisting = callerOwnedFg
        ? snapshotExternalTopLevelWindows()
        : std::unordered_set<HWND>{};
    grantForegroundPermissionForLaunch(assocExeLower, callerOwnedFg);

    struct LaunchState {
        std::mutex mutex;
        std::condition_variable cv;
        bool finished = false;
        bool success = false;
        DWORD lastError = ERROR_SUCCESS;
        bool callerOwnedFg = false;
        bool isFolderTarget = false;
        std::unordered_set<HWND> preExisting;
        std::wstring assocExeLower;
        std::wstring titleHintLower;
    };

    auto state = std::make_shared<LaunchState>();
    state->callerOwnedFg = callerOwnedFg;
    state->isFolderTarget = isFolderTarget;
    state->preExisting = std::move(preExisting);
    state->assocExeLower = assocExeLower;
    state->titleHintLower = titleHintLower;
    const bool useExplorerDeElevation = preferUnelevated && WinUtils::isCurrentProcessElevated();

    std::thread staThread([state, target, args, workingDir, verb, useExplorerDeElevation, suppressUiErrors]() {
        ScopedStaComGuard comGuard;
        bool launched = false;
        DWORD err = ERROR_SUCCESS;

        AllowSetForegroundWindow(ASFW_ANY);

        if (useExplorerDeElevation) {
            launched = tryShellExecuteViaDesktopExplorer(target, args, workingDir, verb, SW_SHOWNORMAL);
        }

        if (!launched) {
            SHELLEXECUTEINFOW sei{};
            sei.cbSize = sizeof(sei);
            sei.fMask = SEE_MASK_ASYNCOK | (suppressUiErrors ? SEE_MASK_FLAG_NO_UI : 0u);
            sei.lpVerb = verb.empty() ? nullptr : verb.c_str();
            sei.lpFile = target.c_str();
            sei.lpParameters = args.empty() ? nullptr : args.c_str();
            sei.lpDirectory = workingDir.empty() ? nullptr : workingDir.c_str();
            sei.nShow = SW_SHOWNORMAL;
            if (ShellExecuteExW(&sei) != FALSE) {
                launched = true;
            } else {
                err = GetLastError();
            }
        }

        if (launched && state->callerOwnedFg) {
            spawnForegroundHandOffWatchdog(
                state->preExisting,
                state->assocExeLower,
                state->titleHintLower,
                state->isFolderTarget);
        }

        {
            std::lock_guard<std::mutex> lock(state->mutex);
            state->success = launched;
            state->lastError = err;
            state->finished = true;
        }
        state->cv.notify_all();
    });

    const bool onUiThread = MainThreadDispatcher::instance().isOwnerThread();
    const auto waitBudget = onUiThread
        ? std::chrono::milliseconds(180)
        : std::chrono::milliseconds(1500);

    bool completedInTime = false;
    bool ok = false;
    DWORD err = ERROR_SUCCESS;
    {
        std::unique_lock<std::mutex> lock(state->mutex);
        completedInTime = state->cv.wait_for(lock, waitBudget, [&state]() { return state->finished; });
        if (completedInTime) {
            ok = state->success;
            err = state->lastError;
        }
    }

    if (completedInTime) {
        if (staThread.joinable()) staThread.join();
        if (!ok) {
            LOG_WARN("WinUtils: shell launch failed, error={}, target={}",
                     err, WinUtils::wstringToUtf8(target));
        }
        return ok;
    }

    if (staThread.joinable()) {
        staThread.detach();
    }
    LOG_WARN("WinUtils: shell launch exceeded {}ms wait budget on {} thread; detached STA worker for {}",
             waitBudget.count(), onUiThread ? "UI" : "worker", WinUtils::wstringToUtf8(target));
    return true;
}

}  // namespace

bool WinUtils::openProgram(const std::wstring& filePath,
                           const std::wstring& args,
                           const std::wstring& workingDir) {
    if (filePath.empty()) return false;
    const auto first = filePath.find_first_not_of(L" \t\r\n");
    if (first == std::wstring::npos) return false;
    const auto last = filePath.find_last_not_of(L" \t\r\n");
    const std::wstring trimmed = filePath.substr(first, last - first + 1);

    if (startsWithAsciiCaseInsensitiveW(trimmed, L"http://") ||
        startsWithAsciiCaseInsensitiveW(trimmed, L"https://")) {
        return openUrl(trimmed);
    }

    const bool isShellUri = startsWithAsciiCaseInsensitiveW(trimmed, L"shell:");
    if (!isShellUri) {
        // 仅对含路径分隔符或盘符的显式本地路径做存在性与目录路由预检；裸程序名（如 notepad.exe）交由 Shell/PATH 解析
        const bool looksExplicitPath =
            trimmed.find(L'\\') != std::wstring::npos ||
            trimmed.find(L'/') != std::wstring::npos ||
            (trimmed.size() >= 2 && trimmed[1] == L':');
        if (looksExplicitPath) {
            const DWORD attrs = GetFileAttributesW(trimmed.c_str());
            if (attrs == INVALID_FILE_ATTRIBUTES) {
                LOG_WARN("WinUtils: openProgram target no longer exists: {}", wstringToUtf8(trimmed));
                return false;
            }
            if (args.empty() && (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0) {
                return openDirectory(trimmed);
            }
        }
    }

    std::wstring effectiveDir = workingDir;
    if (effectiveDir.empty() && !isShellUri) {
        std::error_code ec;
        const std::filesystem::path p(trimmed);
        if (!std::filesystem::is_directory(p, ec) && p.has_parent_path()) {
            const auto parent = p.parent_path();
            if (!parent.empty() && std::filesystem::is_directory(parent, ec)) {
                effectiveDir = parent.wstring();
            }
        }
    }

    return launchShellTargetBoundedSta(
        trimmed,
        args,
        effectiveDir,
        isShellUri ? L"" : L"open",
        /*preferUnelevated=*/true,
        /*suppressUiErrors=*/true);
}

bool WinUtils::openFile(const std::wstring& filePath) {
    if (filePath.empty()) return false;
    const auto first = filePath.find_first_not_of(L" \t\r\n");
    if (first == std::wstring::npos) return false;
    const auto last = filePath.find_last_not_of(L" \t\r\n");
    const std::wstring trimmed = filePath.substr(first, last - first + 1);

    if (startsWithAsciiCaseInsensitiveW(trimmed, L"http://") ||
        startsWithAsciiCaseInsensitiveW(trimmed, L"https://")) {
        return openUrl(trimmed);
    }
    if (!startsWithAsciiCaseInsensitiveW(trimmed, L"shell:")) {
        const DWORD attrs = GetFileAttributesW(trimmed.c_str());
        if (attrs == INVALID_FILE_ATTRIBUTES) {
            LOG_WARN("WinUtils: openFile target no longer exists: {}", wstringToUtf8(trimmed));
            return false;
        }
        // 本地文件夹（含目录符号链接/联接点）统一路由至 FileManagerLauncher 策略引擎，
        // 彻底杜绝搜索 Enter / 双击 / QuickLook / 快捷动作打开目录时绕过用户指定的第三方文件管理器
        if ((attrs & FILE_ATTRIBUTE_DIRECTORY) != 0) {
            return openDirectory(trimmed);
        }
    }
    return openProgram(trimmed);
}

bool WinUtils::openUrl(const std::wstring& url) {
    if (url.empty()) return false;
    const auto first = url.find_first_not_of(L" \t\r\n");
    if (first == std::wstring::npos) return false;
    const auto last = url.find_last_not_of(L" \t\r\n");
    const std::wstring trimmed = url.substr(first, last - first + 1);

    if (!startsWithAsciiCaseInsensitiveW(trimmed, L"http://") &&
        !startsWithAsciiCaseInsensitiveW(trimmed, L"https://")) {
        LOG_WARN("WinUtils: openUrl rejected non-http(s) scheme: {}", wstringToUtf8(trimmed));
        return false;
    }
    if (trimmed == L"http://" || trimmed == L"https://") {
        LOG_WARN("WinUtils: openUrl rejected incomplete scheme: {}", wstringToUtf8(trimmed));
        return false;
    }
    return launchShellTargetBoundedSta(
        trimmed,
        L"",
        L"",
        L"open",
        /*preferUnelevated=*/true,
        /*suppressUiErrors=*/true);
}

bool WinUtils::openWithNotepad(const std::wstring& filePath) {
    if (filePath.empty()) return false;
    const std::wstring args = L"\"" + filePath + L"\"";
    return launchShellTargetBoundedSta(
        L"notepad.exe",
        args,
        L"",
        L"open",
        /*preferUnelevated=*/true,
        /*suppressUiErrors=*/true);
}

bool WinUtils::openFileAsAdmin(const std::wstring& filePath) {
    if (filePath.empty()) return false;
    return launchShellTargetBoundedSta(
        filePath,
        L"",
        L"",
        L"runas",
        /*preferUnelevated=*/false,
        /*suppressUiErrors=*/false);
}

bool WinUtils::showFileProperties(const std::wstring& filePath) {
    if (filePath.empty()) return false;
    if (GetFileAttributesW(filePath.c_str()) == INVALID_FILE_ATTRIBUTES) return false;
    const HRESULT oleResult = OleInitialize(nullptr);
    SHELLEXECUTEINFOW info{};
    info.cbSize = sizeof(info);
    info.fMask = SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI;
    info.lpVerb = L"properties";
    info.lpFile = filePath.c_str();
    info.nShow = SW_SHOWNORMAL;
    const bool success = ShellExecuteExW(&info) != FALSE;
    const DWORD error = success ? ERROR_SUCCESS : GetLastError();
    if (oleResult == S_OK || oleResult == S_FALSE) OleUninitialize();
    if (!success) {
        LOG_WARN("WinUtils: show properties failed, error={}, path={}", error, wstringToUtf8(filePath));
    }
    return success;
}

bool WinUtils::setShortcutAppUserModelId(const std::wstring& shortcutPath, const std::wstring& aumid) {
    if (shortcutPath.empty() || aumid.empty()) return false;
    IShellLinkW* psl = nullptr;
    HRESULT hr = CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&psl));
    if (FAILED(hr) || !psl) return false;

    IPersistFile* ppf = nullptr;
    hr = psl->QueryInterface(IID_PPV_ARGS(&ppf));
    if (SUCCEEDED(hr) && ppf) {
        hr = ppf->Load(shortcutPath.c_str(), STGM_READWRITE);
        if (SUCCEEDED(hr)) {
            IPropertyStore* pps = nullptr;
            hr = psl->QueryInterface(IID_PPV_ARGS(&pps));
            if (SUCCEEDED(hr) && pps) {
                PROPVARIANT pv;
                InitPropVariantFromString(aumid.c_str(), &pv);
                hr = pps->SetValue(PKEY_AppUserModel_ID, pv);
                if (SUCCEEDED(hr)) {
                    pps->Commit();
                }
                PropVariantClear(&pv);
                pps->Release();
                if (SUCCEEDED(hr)) {
                    hr = ppf->Save(shortcutPath.c_str(), TRUE);
                }
            }
        }
        ppf->Release();
    }
    psl->Release();
    return SUCCEEDED(hr);
}

bool WinUtils::syncSingleShortcutMetadata(const std::wstring& shortcutPath, const std::wstring& aumid, bool forceRefresh) {
    if (shortcutPath.empty() || aumid.empty()) return false;
    std::error_code ec;
    if (!std::filesystem::exists(shortcutPath, ec) || ec) return false;

    Microsoft::WRL::ComPtr<IShellLinkW> pslRead;
    if (FAILED(CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&pslRead))) || !pslRead) {
        return false;
    }
    Microsoft::WRL::ComPtr<IPersistFile> ppfRead;
    if (FAILED(pslRead.As(&ppfRead)) || !ppfRead) {
        return false;
    }
    if (FAILED(ppfRead->Load(shortcutPath.c_str(), STGM_READ))) {
        return false;
    }

    wchar_t targetBuf[MAX_PATH]{};
    pslRead->GetPath(targetBuf, MAX_PATH, nullptr, 0);
    const std::wstring targetPath(targetBuf);

    wchar_t iconBuf[MAX_PATH]{};
    int iconIdx = 0;
    pslRead->GetIconLocation(iconBuf, MAX_PATH, &iconIdx);

    std::wstring existingAumid;
    Microsoft::WRL::ComPtr<IPropertyStore> ppsRead;
    if (SUCCEEDED(pslRead.As(&ppsRead)) && ppsRead) {
        PROPVARIANT pv;
        PropVariantInit(&pv);
        if (SUCCEEDED(ppsRead->GetValue(PKEY_AppUserModel_ID, &pv))) {
            if ((pv.vt == VT_LPWSTR || pv.vt == VT_BSTR) && pv.pwszVal != nullptr) {
                existingAumid = pv.pwszVal;
            }
        }
        PropVariantClear(&pv);
    }

    // 图标定位严格锚定该快捷方式自身的有效 TargetPath，严禁开发构建目录 (deploy_dist) 或临时测试目录跨路径篡改已安装快捷方式；
    // 统一经 GetLongPathNameW 规范化 8.3 短路径（如 C:\Users\RUNNER~1 -> runneradmin），确保快捷方式比对跨环境严格幂等。
    auto normalizeShortcutPathForCompare = [](const std::wstring& raw) -> std::wstring {
        if (raw.empty()) return {};
        const DWORD needed = GetLongPathNameW(raw.c_str(), nullptr, 0);
        if (needed > 1 && needed < 32768) {
            std::wstring longPath(static_cast<size_t>(needed), L'\0');
            const DWORD written = GetLongPathNameW(raw.c_str(), longPath.data(), needed);
            if (written > 0 && written < needed) {
                longPath.resize(static_cast<size_t>(written));
                return longPath;
            }
        }
        return raw;
    };

    std::wstring desiredIconPath;
    if (!targetPath.empty() && std::filesystem::exists(targetPath, ec) && !ec) {
        desiredIconPath = normalizeShortcutPathForCompare(targetPath);
    }
    const std::wstring normalizedExistingIcon = normalizeShortcutPathForCompare(iconBuf);

    const bool needAumid = (existingAumid != aumid);
    const bool needIcon = !desiredIconPath.empty() &&
        (forceRefresh || iconIdx != 0 || _wcsicmp(normalizedExistingIcon.c_str(), desiredIconPath.c_str()) != 0);

    if (!needAumid && !needIcon) {
        return false;
    }

    // 释放只读句柄后再以读写模式打开并原子落盘
    ppsRead.Reset();
    ppfRead.Reset();
    pslRead.Reset();

    Microsoft::WRL::ComPtr<IShellLinkW> pslWrite;
    if (FAILED(CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&pslWrite))) || !pslWrite) {
        return false;
    }
    Microsoft::WRL::ComPtr<IPersistFile> ppfWrite;
    if (FAILED(pslWrite.As(&ppfWrite)) || !ppfWrite) {
        return false;
    }
    if (FAILED(ppfWrite->Load(shortcutPath.c_str(), STGM_READWRITE))) {
        return false;
    }

    if (needAumid) {
        Microsoft::WRL::ComPtr<IPropertyStore> ppsWrite;
        if (SUCCEEDED(pslWrite.As(&ppsWrite)) && ppsWrite) {
            PROPVARIANT pv;
            if (SUCCEEDED(InitPropVariantFromString(aumid.c_str(), &pv))) {
                if (SUCCEEDED(ppsWrite->SetValue(PKEY_AppUserModel_ID, pv))) {
                    ppsWrite->Commit();
                }
                PropVariantClear(&pv);
            }
        }
    }

    if (needIcon) {
        pslWrite->SetIconLocation(desiredIconPath.c_str(), 0);
    }

    if (FAILED(ppfWrite->Save(shortcutPath.c_str(), TRUE))) {
        return false;
    }

    SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, shortcutPath.c_str(), nullptr);
    return true;
}

void WinUtils::syncApplicationShortcuts(bool forceRefresh) {
    // 便携版严格保持零宿主快捷方式副作用，防止临时解压目录污染任务栏/开始菜单图标定位
    if (!forceRefresh && isPortableMode()) {
        return;
    }

    const std::wstring aumid = L"Yy1.Tools3000";
    bool anyUpdated = false;

    // 1. 获取用户及公共目录下的开始菜单与桌面路径
    const int csidls[] = {
        CSIDL_PROGRAMS,
        CSIDL_COMMON_PROGRAMS,
        CSIDL_DESKTOPDIRECTORY,
        CSIDL_COMMON_DESKTOPDIRECTORY
    };

    for (int csidl : csidls) {
        wchar_t folderPath[MAX_PATH]{};
        if (SUCCEEDED(SHGetFolderPathW(nullptr, csidl, nullptr, SHGFP_TYPE_CURRENT, folderPath))) {
            const std::filesystem::path baseDir(folderPath);

            std::filesystem::path toolsLnk = (csidl == CSIDL_PROGRAMS || csidl == CSIDL_COMMON_PROGRAMS)
                ? (baseDir / L"Tools3000" / L"Tools3000.lnk")
                : (baseDir / L"Tools3000.lnk");

            std::error_code ec;
            if (std::filesystem::exists(toolsLnk, ec) && !ec) {
                if (syncSingleShortcutMetadata(toolsLnk.wstring(), aumid, forceRefresh)) {
                    anyUpdated = true;
                }
            }
        }
    }

    // 2. 同步刷新用户已固定在任务栏上的 Tools3000.lnk 快捷方式图标
    wchar_t appDataPath[MAX_PATH]{};
    if (SUCCEEDED(SHGetFolderPathW(nullptr, CSIDL_APPDATA, nullptr, SHGFP_TYPE_CURRENT, appDataPath))) {
        const std::filesystem::path pinnedTaskBarLnk =
            std::filesystem::path(appDataPath) / L"Microsoft" / L"Internet Explorer" /
            L"Quick Launch" / L"User Pinned" / L"TaskBar" / L"Tools3000.lnk";
        std::error_code ec;
        if (std::filesystem::exists(pinnedTaskBarLnk, ec) && !ec) {
            if (syncSingleShortcutMetadata(pinnedTaskBarLnk.wstring(), aumid, forceRefresh)) {
                anyUpdated = true;
            }
        }
    }

    // 仅在实际修复了快捷方式或显式强制刷新 (--update-shortcuts) 时通知 Shell 重刷图标缓存，消除冷启动桌面闪烁
    if (anyUpdated || forceRefresh) {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, nullptr, nullptr);
    }
}

}  // namespace tools3000::core
