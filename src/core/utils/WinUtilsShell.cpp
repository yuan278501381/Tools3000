// ─────────────────────────────────────────────────────────────────────────────
// WinUtilsShell.cpp — Shell 执行、Explorer 定位、高清文件图标提取与快捷方式 AUMID 同步
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/WinUtils.h"
#include "core/utils/WinUtilsInternal.h"
#include "core/utils/LnkBinaryParser.h"
#include "core/utils/WinUtilsShellWorkers.h"
#include "core/utils/OutOfProcessShellWorker.h"
#include "core/utils/ArkeIntegrationClient.h"
#include "core/utils/FileManagerLauncher.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/logger/Logger.h"

#include <windows.h>
#include <shellapi.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <shlwapi.h>
#include <gdiplus.h>
#include <wrl/client.h>
#include <propsys.h>
#include <propkey.h>
#include <propvarutil.h>
#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <cstring>
#include <cwctype>
#include <deque>
#include <functional>
#include <memory>
#include <mutex>
#include <string_view>
#include <system_error>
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

HICON extractStandaloneIconFileZeroShell(const std::wstring& iconPath, bool isCursor) noexcept {
    if (iconPath.empty()) return nullptr;
    HANDLE hImg = LoadImageW(
        nullptr,
        iconPath.c_str(),
        isCursor ? IMAGE_CURSOR : IMAGE_ICON,
        32,
        32,
        LR_LOADFROMFILE);
    if (hImg) {
        return reinterpret_cast<HICON>(hImg);
    }
    return extractEmbeddedResourceIcon(iconPath, 0);
}

std::wstring expandAndCleanIconModulePath(std::wstring raw) {
    while (!raw.empty() && std::iswspace(raw.front())) raw.erase(raw.begin());
    while (!raw.empty() && std::iswspace(raw.back())) raw.pop_back();
    if (raw.size() >= 2 && raw.front() == L'"' && raw.back() == L'"') {
        raw = raw.substr(1, raw.size() - 2);
    }
    if (raw.empty()) return {};
    if (raw.find(L'%') != std::wstring::npos) {
        wchar_t expanded[MAX_PATH * 4]{};
        const DWORD len = ExpandEnvironmentStringsW(
            raw.c_str(), expanded, static_cast<DWORD>(std::size(expanded)));
        if (len > 0 && len < std::size(expanded)) {
            raw.assign(expanded);
        }
    }
    if (GetFileAttributesW(raw.c_str()) == INVALID_FILE_ATTRIBUTES &&
        raw.find(L'\\') == std::wstring::npos &&
        raw.find(L'/') == std::wstring::npos &&
        raw.find(L':') == std::wstring::npos) {
        wchar_t searched[MAX_PATH * 2]{};
        const DWORD sLen = SearchPathW(
            nullptr, raw.c_str(), nullptr,
            static_cast<DWORD>(std::size(searched)), searched, nullptr);
        if (sLen > 0 && sLen < std::size(searched)) {
            raw.assign(searched, sLen);
        }
    }
    return raw;
}

std::wstring extractLowerExtNoDot(const std::wstring& path) {
    std::wstring ext = WinUtils::toLower(std::filesystem::path(path).extension().wstring());
    if (ext.rfind(L".", 0) == 0) {
        ext = ext.substr(1);
    }
    return ext;
}

HICON resolveMscIconZeroShell(const std::wstring& mscPath);

HICON extractDirectFileIconZeroShell(const std::wstring& filePath,
                                     const std::wstring& normalizedExt,
                                     bool hasExplicitResourceIndex,
                                     int explicitResourceIndex,
                                     int depth = 0) {
    if (filePath.empty() || depth > 2) return nullptr;

    if (hasExplicitResourceIndex) {
        return extractEmbeddedResourceIcon(filePath, explicitResourceIndex);
    }
    if (normalizedExt == L"ico" || normalizedExt == L"cur") {
        return extractStandaloneIconFileZeroShell(filePath, normalizedExt == L"cur");
    }
    if (normalizedExt == L"exe" || normalizedExt == L"dll" ||
        normalizedExt == L"cpl" || normalizedExt == L"scr" ||
        normalizedExt == L"icl" || normalizedExt == L"mun") {
        return extractEmbeddedResourceIcon(filePath, 0);
    }
    if (normalizedExt == L"msc") {
        return resolveMscIconZeroShell(filePath);
    }
    if (normalizedExt == L"lnk") {
        lnk_detail::LnkIconHint hint{};
        if (lnk_detail::parseLocalLnkIconHint(filePath, hint)) {
            if (!hint.iconLocation.empty()) {
                const std::wstring iconExt = extractLowerExtNoDot(hint.iconLocation);
                if (iconExt == L"ico" || iconExt == L"cur") {
                    if (HICON hIcon = extractStandaloneIconFileZeroShell(hint.iconLocation, iconExt == L"cur")) {
                        return hIcon;
                    }
                } else if (HICON hIcon = extractEmbeddedResourceIcon(hint.iconLocation, hint.iconIndex)) {
                    return hIcon;
                }
            }
            if (!hint.targetPath.empty() && !hint.targetIsDirectory) {
                const std::wstring targetExt = extractLowerExtNoDot(hint.targetPath);
                if (targetExt == L"exe" || targetExt == L"dll" || targetExt == L"cpl" ||
                    targetExt == L"scr" || targetExt == L"ico" || targetExt == L"cur" ||
                    targetExt == L"msc") {
                    if (HICON hIcon = extractDirectFileIconZeroShell(
                            hint.targetPath, targetExt, false, 0, depth + 1)) {
                        return hIcon;
                    }
                }
            }
        }
    }
    return nullptr;
}

HICON resolveRegistryDefaultIconZeroShell(const std::wstring& normalizedExt) {
    if (normalizedExt.empty()) return nullptr;
    const std::wstring dotExt = L"." + normalizedExt;
    wchar_t rawIconLoc[MAX_PATH * 4]{};
    DWORD cch = static_cast<DWORD>(std::size(rawIconLoc));
    const HRESULT hr = AssocQueryStringW(
        ASSOCF_NOTRUNCATE | ASSOCF_INIT_IGNOREUNKNOWN,
        ASSOCSTR_DEFAULTICON,
        dotExt.c_str(),
        nullptr,
        rawIconLoc,
        &cch);
    if (FAILED(hr) || rawIconLoc[0] == L'\0') {
        return nullptr;
    }

    std::wstring raw(rawIconLoc);
    if (raw == L"%1" || raw == L"\"%1\"" || raw == L"%1,0") {
        return nullptr;
    }

    std::wstring modulePart;
    int iconIndex = 0;
    const bool hasIdx = splitResourceIconLocation(raw, modulePart, iconIndex);
    std::wstring resolvedPath = expandAndCleanIconModulePath(hasIdx ? modulePart : raw);
    if (resolvedPath.empty() || resolvedPath == L"%1") {
        return nullptr;
    }
    if (GetFileAttributesW(resolvedPath.c_str()) == INVALID_FILE_ATTRIBUTES) {
        return nullptr;
    }
    const std::wstring modExt = extractLowerExtNoDot(resolvedPath);
    if (!hasIdx && (modExt == L"ico" || modExt == L"cur")) {
        return extractStandaloneIconFileZeroShell(resolvedPath, modExt == L"cur");
    }
    return extractEmbeddedResourceIcon(resolvedPath, hasIdx ? iconIndex : 0);
}

HICON extractSystemFallbackIconZeroShell(const std::wstring& normalizedExt, bool isDirectory) {
    auto tryModule = [](const wchar_t* moduleName, int idx) -> HICON {
        const std::wstring resolved = expandAndCleanIconModulePath(moduleName);
        if (resolved.empty()) return nullptr;
        return extractEmbeddedResourceIcon(resolved, idx);
    };

    if (isDirectory) {
        if (HICON h = tryModule(L"%SystemRoot%\\System32\\imageres.dll", -3)) return h;
        return tryModule(L"%SystemRoot%\\System32\\shell32.dll", 3);
    }
    if (normalizedExt == L"exe" || normalizedExt == L"com" ||
        normalizedExt == L"bat" || normalizedExt == L"cmd" || normalizedExt == L"scr") {
        if (HICON h = tryModule(L"%SystemRoot%\\System32\\imageres.dll", -15)) return h;
        return tryModule(L"%SystemRoot%\\System32\\shell32.dll", 2);
    }
    if (normalizedExt == L"cpl") {
        if (HICON h = tryModule(L"%SystemRoot%\\System32\\shell32.dll", -154)) return h;
    }
    if (normalizedExt == L"msc") {
        if (HICON h = tryModule(L"%SystemRoot%\\System32\\mmc.exe", 0)) return h;
    }
    if (HICON h = tryModule(L"%SystemRoot%\\System32\\imageres.dll", -2)) return h;
    return tryModule(L"%SystemRoot%\\System32\\shell32.dll", 0);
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

HICON resolveMscIconZeroShell(const std::wstring& mscPath) {
    std::wstring iconDll;
    int iconIdx = 0;
    if (!resolveMscEmbeddedIconLocation(mscPath, iconDll, iconIdx)) {
        return nullptr;
    }
    return extractEmbeddedResourceIcon(iconDll, iconIdx);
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

std::string encodeHiconToPngDataUri(HICON hIcon) {
    if (!hIcon) return {};
    std::string base64;
    ICONINFO iconInfo{};
    if (GetIconInfo(hIcon, &iconInfo)) {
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
                DrawIconEx(hdcMem, 0, 0, hIcon, width, height, 0, nullptr, DI_NORMAL);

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
                    maskBi.bmiHeader.biHeight = -maskHeight;
                    maskBi.bmiHeader.biPlanes = 1;
                    maskBi.bmiHeader.biBitCount = 32;
                    maskBi.bmiHeader.biCompression = BI_RGB;

                    std::vector<uint32_t> maskPixels(
                        static_cast<size_t>(width) * static_cast<size_t>(maskHeight), 0u);
                    if (GetDIBits(hdcScreen, iconInfo.hbmMask, 0, static_cast<UINT>(maskHeight),
                                  maskPixels.data(), &maskBi, DIB_RGB_COLORS) > 0) {
                        for (int i = 0; i < totalPixels; ++i) {
                            if ((maskPixels[static_cast<size_t>(i)] & 0x00FFFFFFu) == 0x00FFFFFFu) {
                                pixels[i] = 0x00000000u;
                            } else {
                                pixels[i] |= 0xFF000000u;
                            }
                        }
                    }
                }

                base64 = encodeBgraBufferToPngDataUri(static_cast<const BYTE*>(pBits), width, height);

                SelectObject(hdcMem, hOldBmp);
                DeleteObject(hDIB);
            }
            DeleteDC(hdcMem);
            ReleaseDC(nullptr, hdcScreen);
        }
        if (iconInfo.hbmColor) DeleteObject(iconInfo.hbmColor);
        if (iconInfo.hbmMask) DeleteObject(iconInfo.hbmMask);
    }
    DestroyIcon(hIcon);
    return base64;
}

struct NormalizedIconLookup {
    std::wstring effectiveFilePath;
    std::wstring normalizedExt;
    std::wstring key;
    int explicitResourceIndex = 0;
    bool hasExplicitResourceIndex = false;
    bool isShellUri = false;
    bool useInstanceIcon = false;
    bool isDirectory = false;
};

NormalizedIconLookup normalizeIconLookup(const std::wstring& extension,
                                         bool isDirectory,
                                         const std::wstring& filePath) {
    NormalizedIconLookup info{};
    info.isDirectory = isDirectory;
    info.effectiveFilePath = filePath;
    info.hasExplicitResourceIndex =
        !isDirectory && splitResourceIconLocation(filePath, info.effectiveFilePath, info.explicitResourceIndex);

    std::wstring rawExt = extension;
    if (!isDirectory &&
        (rawExt.find(L'\\') != std::wstring::npos || rawExt.find(L'/') != std::wstring::npos)) {
        if (info.effectiveFilePath.empty()) {
            info.effectiveFilePath = rawExt;
        }
        rawExt = std::filesystem::path(rawExt).extension().wstring();
    } else if (!isDirectory && rawExt.size() > 1 && rawExt.front() != L'.') {
        const size_t lastDot = rawExt.rfind(L'.');
        if (lastDot != std::wstring::npos && lastDot > 0) {
            rawExt = rawExt.substr(lastDot);
        }
    }

    info.normalizedExt = WinUtils::toLower(rawExt);
    if (info.normalizedExt.rfind(L".", 0) == 0) {
        info.normalizedExt = info.normalizedExt.substr(1);
    }
    if (info.normalizedExt.empty() && !isDirectory && !info.effectiveFilePath.empty()) {
        std::wstring extFromPath =
            WinUtils::toLower(std::filesystem::path(info.effectiveFilePath).extension().wstring());
        if (extFromPath.rfind(L".", 0) == 0) {
            extFromPath = extFromPath.substr(1);
        }
        info.normalizedExt = std::move(extFromPath);
    }

    info.isShellUri = startsWithAsciiCaseInsensitiveW(info.effectiveFilePath, L"shell:");
    const bool hasLocalFilePath =
        !info.effectiveFilePath.empty() && info.effectiveFilePath.rfind(L"\\\\", 0) != 0;
    info.useInstanceIcon =
        !isDirectory && hasLocalFilePath &&
        (info.isShellUri || info.hasExplicitResourceIndex || isDynamicInstanceIconExtension(info.normalizedExt));

    if (isDirectory) {
        info.key = L"::dir::";
    } else if (info.useInstanceIcon) {
        std::wstring normalizedPath = WinUtils::toLower(info.effectiveFilePath);
        std::replace(normalizedPath.begin(), normalizedPath.end(), L'/', L'\\');
        info.key = L"path:" + normalizedPath;
        if (info.hasExplicitResourceIndex) {
            info.key += L"," + std::to_wstring(info.explicitResourceIndex);
        }
    } else {
        info.key = L"ext:" + info.normalizedExt;
    }
    return info;
}

class ScopedHddIconIoGate final {
public:
    static constexpr int kMaxConcurrentHddProbes = 2;

    explicit ScopedHddIconIoGate(bool onRotationalHdd) {
        if (!onRotationalHdd) return;
        std::unique_lock<std::mutex> lock(gateMutex());
        gateCv().wait(lock, []() { return activeCount() < kMaxConcurrentHddProbes; });
        ++activeCount();
        m_acquired = true;
    }

    ~ScopedHddIconIoGate() {
        if (!m_acquired) return;
        {
            std::lock_guard<std::mutex> lock(gateMutex());
            if (activeCount() > 0) --activeCount();
        }
        gateCv().notify_one();
    }

    ScopedHddIconIoGate(const ScopedHddIconIoGate&) = delete;
    ScopedHddIconIoGate& operator=(const ScopedHddIconIoGate&) = delete;

private:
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

    bool m_acquired = false;
};

// 纯 Win32 零 Shell 图标提取快路径（零 COM、零第三方 Shell 扩展、亚毫秒）
std::string tryExtractIconZeroShellFastPath(const NormalizedIconLookup& info) {
    HICON hIcon = nullptr;
    if (info.useInstanceIcon && !info.isShellUri) {
        ScopedHddIconIoGate hddIoGate(
            WinUtils::isPathOnRotationalDisk(std::filesystem::path(info.effectiveFilePath)));
        const DWORD attrs = GetFileAttributesW(info.effectiveFilePath.c_str());
        if (attrs != INVALID_FILE_ATTRIBUTES) {
            hIcon = extractDirectFileIconZeroShell(
                info.effectiveFilePath,
                info.normalizedExt,
                info.hasExplicitResourceIndex,
                info.explicitResourceIndex);
        }
    } else if (!info.useInstanceIcon && !info.isDirectory && !info.normalizedExt.empty()) {
        hIcon = resolveRegistryDefaultIconZeroShell(info.normalizedExt);
    }

    if (!hIcon) return {};
    return encodeHiconToPngDataUri(hIcon);
}

// 仅在短命隔离 Shell Worker 子进程内部允许调用 Windows Shell COM / SHGetFileInfoW(SHGFI_ICON)
std::string extractIconViaShellApisInsideWorkerOnly(const NormalizedIconLookup& info) {
    ScopedStaComGuard comGuard;
    if (info.isShellUri) {
        std::string shellBase64 = extractShellItemImageBase64(info.effectiveFilePath);
        if (!shellBase64.empty()) {
            return shellBase64;
        }
    }

    SHFILEINFOW sfi{};
    DWORD_PTR hr = 0;
    if (info.useInstanceIcon && !info.isShellUri) {
        const DWORD attrs = GetFileAttributesW(info.effectiveFilePath.c_str());
        if (attrs != INVALID_FILE_ATTRIBUTES) {
            hr = SHGetFileInfoW(
                info.effectiveFilePath.c_str(),
                0,
                &sfi,
                sizeof(sfi),
                SHGFI_ICON | SHGFI_LARGEICON);
            if (!hr || !sfi.hIcon) {
                hr = SHGetFileInfoW(
                    info.effectiveFilePath.c_str(),
                    0,
                    &sfi,
                    sizeof(sfi),
                    SHGFI_ICON | SHGFI_SMALLICON);
            }
        }
    }

    if (!hr || !sfi.hIcon) {
        std::wstring fakePath = info.isDirectory
            ? L"folder"
            : (info.normalizedExt.empty() ? L"dummy" : (L"dummy." + info.normalizedExt));
        const DWORD fakeAttrs = info.isDirectory ? FILE_ATTRIBUTE_DIRECTORY : FILE_ATTRIBUTE_NORMAL;
        hr = SHGetFileInfoW(
            fakePath.c_str(),
            fakeAttrs,
            &sfi,
            sizeof(sfi),
            SHGFI_USEFILEATTRIBUTES | SHGFI_ICON | SHGFI_LARGEICON);
        if (!hr || !sfi.hIcon) {
            hr = SHGetFileInfoW(
                fakePath.c_str(),
                fakeAttrs,
                &sfi,
                sizeof(sfi),
                SHGFI_USEFILEATTRIBUTES | SHGFI_ICON | SHGFI_SMALLICON);
        }
    }

    if (!hr || !sfi.hIcon) {
        SHGetFileInfoW(
            L"dummy",
            FILE_ATTRIBUTE_NORMAL,
            &sfi,
            sizeof(sfi),
            SHGFI_USEFILEATTRIBUTES | SHGFI_ICON | SHGFI_LARGEICON);
    }

    return sfi.hIcon ? encodeHiconToPngDataUri(sfi.hIcon) : std::string{};
}

void storeIconCacheEntry(const std::wstring& key, const std::string& base64) {
    std::lock_guard<std::mutex> lock(fileTypeIconCacheMutex());
    auto& cache = fileTypeIconCache();
    if (cache.size() >= 4096) {
        cache.clear();
    }
    cache[key] = base64;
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
    const NormalizedIconLookup info = normalizeIconLookup(extension, isDirectory, filePath);

    {
        std::lock_guard<std::mutex> lock(fileTypeIconCacheMutex());
        auto& cache = fileTypeIconCache();
        auto it = cache.find(info.key);
        if (it != cache.end()) return it->second;
    }

    // 1. 纯 Win32 零 Shell 快路径（.exe/.dll/.cpl/.ico/.scr/.msc、可二进制解析的 .lnk、有明确 DefaultIcon 的静态后缀）
    std::string base64 = tryExtractIconZeroShellFastPath(info);

    // 2. Shell 兜底严格进程外隔离：主进程绝不调用 SHGetFileInfoW(SHGFI_ICON) 或 IShellItemImageFactory
    if (base64.empty()) {
        if (OutOfProcessShellWorker::isRunningInsideShellWorker()) {
            base64 = extractIconViaShellApisInsideWorkerOnly(info);
        } else if (OutOfProcessShellWorker::isWorkerBinaryAvailable()) {
            std::unordered_map<std::wstring, std::string> workerIcons;
            ShellIconBatchItem item{};
            item.key = info.key;
            item.extension = extension;
            item.isDirectory = isDirectory;
            item.filePath = filePath;
            if (OutOfProcessShellWorker::extractIconsBatchOutOfProcess({std::move(item)}, workerIcons, 3500u)) {
                auto wit = workerIcons.find(info.key);
                if (wit != workerIcons.end()) {
                    base64 = std::move(wit->second);
                }
            }
        }
    }

    // 3. 最终纯 Win32 系统内置图标兜底（测试环境/无 Worker 降级态下依然保证有效 PNG 且主进程 0 Shell 污染）
    if (base64.empty()) {
        if (HICON fallbackIcon = extractSystemFallbackIconZeroShell(info.normalizedExt, info.isDirectory)) {
            base64 = encodeHiconToPngDataUri(fallbackIcon);
        }
    }

    storeIconCacheEntry(info.key, base64);
    return base64;
}

std::vector<std::string> WinUtils::batchGetFileTypeIconsBase64(
    const std::vector<FileTypeIconQuery>& queries) {
    std::vector<std::string> results(queries.size());
    if (queries.empty()) return results;

    std::vector<NormalizedIconLookup> infos;
    infos.reserve(queries.size());
    for (const auto& q : queries) {
        infos.push_back(normalizeIconLookup(q.extension, q.isDirectory, q.filePath));
    }

    // 1. 一次加锁批量查缓存
    std::vector<size_t> cacheMissIndices;
    cacheMissIndices.reserve(queries.size());
    {
        std::lock_guard<std::mutex> lock(fileTypeIconCacheMutex());
        auto& cache = fileTypeIconCache();
        for (size_t i = 0; i < infos.size(); ++i) {
            auto it = cache.find(infos[i].key);
            if (it != cache.end()) {
                results[i] = it->second;
            } else {
                cacheMissIndices.push_back(i);
            }
        }
    }
    if (cacheMissIndices.empty()) {
        return results;
    }

    // 2. 对缓存未命中项先走纯 Win32 零 Shell 快路径（亚毫秒，0 COM / 0 子进程）
    std::unordered_map<std::wstring, std::string> freshlyResolved;
    std::vector<size_t> needWorkerIndices;
    std::unordered_set<std::wstring> workerKeysAdded;
    std::vector<ShellIconBatchItem> workerBatch;

    for (size_t idx : cacheMissIndices) {
        const auto& info = infos[idx];
        auto resolvedIt = freshlyResolved.find(info.key);
        if (resolvedIt != freshlyResolved.end()) {
            results[idx] = resolvedIt->second;
            continue;
        }
        std::string fastIcon = tryExtractIconZeroShellFastPath(info);
        if (!fastIcon.empty()) {
            results[idx] = fastIcon;
            freshlyResolved.emplace(info.key, std::move(fastIcon));
            continue;
        }
        needWorkerIndices.push_back(idx);
        if (workerKeysAdded.insert(info.key).second) {
            ShellIconBatchItem item{};
            item.key = info.key;
            item.extension = queries[idx].extension;
            item.isDirectory = queries[idx].isDirectory;
            item.filePath = queries[idx].filePath;
            workerBatch.push_back(std::move(item));
        }
    }

    // 3. 所有剩余需要 Shell 兜底的项一次性打包交给单次短命隔离 Worker 提取（0 主进程 Shell 污染）
    if (!workerBatch.empty()) {
        std::unordered_map<std::wstring, std::string> workerIcons;
        if (OutOfProcessShellWorker::isRunningInsideShellWorker()) {
            for (size_t idx : needWorkerIndices) {
                const auto& info = infos[idx];
                if (workerIcons.find(info.key) != workerIcons.end()) continue;
                workerIcons.emplace(info.key, extractIconViaShellApisInsideWorkerOnly(info));
            }
        } else if (OutOfProcessShellWorker::isWorkerBinaryAvailable()) {
            (void)OutOfProcessShellWorker::extractIconsBatchOutOfProcess(workerBatch, workerIcons, 3500u);
        }

        for (size_t idx : needWorkerIndices) {
            const auto& info = infos[idx];
            std::string iconUri;
            if (auto it = workerIcons.find(info.key); it != workerIcons.end() && !it->second.empty()) {
                iconUri = it->second;
            } else if (auto fit = freshlyResolved.find(info.key); fit != freshlyResolved.end()) {
                iconUri = fit->second;
            } else if (HICON fb = extractSystemFallbackIconZeroShell(info.normalizedExt, info.isDirectory)) {
                iconUri = encodeHiconToPngDataUri(fb);
            }
            results[idx] = iconUri;
            freshlyResolved[info.key] = std::move(iconUri);
        }
    }

    // 4. 一次加锁批量回填缓存
    if (!freshlyResolved.empty()) {
        std::lock_guard<std::mutex> lock(fileTypeIconCacheMutex());
        auto& cache = fileTypeIconCache();
        if (cache.size() + freshlyResolved.size() >= 4096) {
            cache.clear();
        }
        for (auto& [k, v] : freshlyResolved) {
            cache[k] = std::move(v);
        }
    }
    return results;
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

constexpr DWORD kForegroundWatchStepMs = 25u;
constexpr DWORD kForegroundWatchMaxMs = 650u;
constexpr DWORD kForegroundWatchAllowExistingAfterMs = 75u;

using shell_launch_detail::BoundedShellWorker;
using shell_launch_detail::kArkeSelectMaxAttempts;
using shell_launch_detail::kArkeSelectPollSleepMs;
using shell_launch_detail::kArkeSelectRetrySleepMs;
using shell_launch_detail::kArkeSelectWaitDeadlineMs;
using shell_launch_detail::kBoundedShellQueueMaxDepth;
using shell_launch_detail::kUiShellWaitBudgetMs;
using shell_launch_detail::kWorkerShellWaitBudgetMs;
using shell_launch_detail::kWorkerShutdownWaitMs;
using shell_launch_detail::resolveSystemExplorerExePath;
using shell_launch_detail::tryCreateProcessDirect;
using shell_launch_detail::tryCreateProcessUnelevatedViaShellToken;

/// 受控单通道前景交接守护器（纯 Win32 HWND 轮询、零 COM、零 detach；新启动自动覆盖抢占旧轮询）
class ForegroundHandoffWorker {
public:
    static ForegroundHandoffWorker& instance() {
        static ForegroundHandoffWorker s_worker;
        return s_worker;
    }

    void schedule(std::unordered_set<HWND> preExisting,
                  std::wstring assocExeLower,
                  std::wstring titleHintLower,
                  bool expectCabinetFolder) {
        std::lock_guard<std::mutex> lock(m_state->mutex);
        if (m_state->stopping) return;
        ensureStartedLocked();
        if (!m_thread) return;

        ++m_state->generation;
        m_state->hasJob = true;
        m_state->preExisting = std::move(preExisting);
        m_state->assocExeLower = std::move(assocExeLower);
        m_state->titleHintLower = std::move(titleHintLower);
        m_state->expectCabinetFolder = expectCabinetFolder;
        m_state->cv.notify_one();
    }

    ~ForegroundHandoffWorker() {
        HANDLE threadToClose = nullptr;
        {
            std::lock_guard<std::mutex> lock(m_state->mutex);
            m_state->stopping = true;
            threadToClose = m_thread;
            m_thread = nullptr;
        }
        m_state->cv.notify_all();
        if (threadToClose) {
            WaitForSingleObject(threadToClose, kWorkerShutdownWaitMs);
            CloseHandle(threadToClose);
        }
    }

private:
    struct State {
        std::mutex mutex;
        std::condition_variable cv;
        bool stopping = false;
        bool hasJob = false;
        uint64_t generation = 0;
        std::unordered_set<HWND> preExisting;
        std::wstring assocExeLower;
        std::wstring titleHintLower;
        bool expectCabinetFolder = false;
    };

    ForegroundHandoffWorker() : m_state(std::make_shared<State>()) {}
    ForegroundHandoffWorker(const ForegroundHandoffWorker&) = delete;
    ForegroundHandoffWorker& operator=(const ForegroundHandoffWorker&) = delete;

    void ensureStartedLocked() {
        if (m_thread) return;
        auto* ctx = new std::shared_ptr<State>(m_state);
        m_thread = CreateThread(nullptr, 0, &ForegroundHandoffWorker::threadProc, ctx, 0, nullptr);
        if (!m_thread) delete ctx;
    }

    static DWORD WINAPI threadProc(LPVOID param) {
        std::unique_ptr<std::shared_ptr<State>> stateHolder(
            static_cast<std::shared_ptr<State>*>(param));
        auto state = *stateHolder;
        stateHolder.reset();

        const DWORD selfPid = GetCurrentProcessId();
        for (;;) {
            uint64_t jobGen = 0;
            std::unordered_set<HWND> preExisting;
            std::wstring assocExeLower;
            std::wstring titleHintLower;
            bool expectCabinetFolder = false;

            {
                std::unique_lock<std::mutex> lock(state->mutex);
                state->cv.wait(lock, [&state]() { return state->stopping || state->hasJob; });
                if (state->stopping) return 0;
                state->hasJob = false;
                jobGen = state->generation;
                preExisting = std::move(state->preExisting);
                assocExeLower = std::move(state->assocExeLower);
                titleHintLower = std::move(state->titleHintLower);
                expectCabinetFolder = state->expectCabinetFolder;
            }

            for (DWORD elapsed = 0; elapsed <= kForegroundWatchMaxMs; elapsed += kForegroundWatchStepMs) {
                {
                    std::lock_guard<std::mutex> lock(state->mutex);
                    if (state->stopping) return 0;
                    if (state->generation != jobGen) break;
                }

                const HWND fg = GetForegroundWindow();
                if (fg && IsWindow(fg) && !WinUtils::isDesktopWindow(fg) && !WinUtils::isTaskbarWindow(fg)) {
                    DWORD fgPid = 0;
                    GetWindowThreadProcessId(fg, &fgPid);
                    if (fgPid != 0 && fgPid != selfPid) break;
                }

                const bool allowExisting = (elapsed >= kForegroundWatchAllowExistingAfterMs);
                const HWND candidate = findExternalLaunchTargetWindow(
                    preExisting, assocExeLower, titleHintLower, expectCabinetFolder, allowExisting);
                if (candidate && IsWindow(candidate)) {
                    (void)WinUtils::activateWindowForeground(candidate);
                    const HWND fgAfter = GetForegroundWindow();
                    DWORD afterPid = 0;
                    if (fgAfter) GetWindowThreadProcessId(fgAfter, &afterPid);
                    if (afterPid != 0 && afterPid != selfPid) break;
                }

                std::unique_lock<std::mutex> lock(state->mutex);
                state->cv.wait_for(
                    lock,
                    std::chrono::milliseconds(kForegroundWatchStepMs),
                    [&state, jobGen]() { return state->stopping || state->generation != jobGen; });
            }
        }
    }

    std::shared_ptr<State> m_state;
    HANDLE m_thread = nullptr;
};

void scheduleForegroundHandOffWatchdog(std::unordered_set<HWND> preExisting,
                                       std::wstring assocExeLower,
                                       std::wstring titleHintLower,
                                       bool expectCabinetFolder) {
    ForegroundHandoffWorker::instance().schedule(
        std::move(preExisting),
        std::move(assocExeLower),
        std::move(titleHintLower),
        expectCabinetFolder);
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

bool launchProcessPreferUnelevated(const std::wstring& appName,
                                   const std::wstring& cmdLine,
                                   const std::wstring& workingDir,
                                   bool preferUnelevated,
                                   DWORD* outLastError = nullptr) noexcept {
    if (preferUnelevated && WinUtils::isCurrentProcessElevated()) {
        DWORD tokenErr = ERROR_SUCCESS;
        if (tryCreateProcessUnelevatedViaShellToken(appName, cmdLine, workingDir, SW_SHOWNORMAL, &tokenErr)) {
            return true;
        }
        if (outLastError) *outLastError = tokenErr;
        return false;
    }
    return tryCreateProcessDirect(appName, cmdLine, workingDir, SW_SHOWNORMAL, outLastError);
}

bool launchExplorerOutOfProcess(const std::wstring& explorerArgs, bool preferUnelevated) {
    const std::wstring explorerExe = resolveSystemExplorerExePath();
    std::wstring cmdLine = L"\"" + explorerExe + L"\"";
    if (!explorerArgs.empty()) {
        cmdLine += L" ";
        cmdLine += explorerArgs;
    }
    DWORD err = ERROR_SUCCESS;
    if (launchProcessPreferUnelevated(explorerExe, cmdLine, L"", preferUnelevated, &err)) {
        return true;
    }
    if (preferUnelevated && WinUtils::isCurrentProcessElevated()) {
        // 令牌降权失败（极罕见 explorer 重启空窗）时回退直接拉起 explorer.exe，仍零 COM
        return tryCreateProcessDirect(explorerExe, cmdLine, L"", SW_SHOWNORMAL, &err);
    }
    return false;
}

bool launchFileManagerTarget(const std::wstring& filePath, FileManagerAction action) {
    if (filePath.empty()) return false;

    const bool callerOwnedFg = isCurrentProcessHoldingForeground();
    std::unordered_set<HWND> preExisting = callerOwnedFg
        ? snapshotExternalTopLevelWindows()
        : std::unordered_set<HWND>{};
    const std::wstring cleanPath = FileManagerLauncher::normalizeTargetPath(filePath);
    if (cleanPath.empty()) return false;

    const DWORD preAttrs = GetFileAttributesW(cleanPath.c_str());
    if (preAttrs == INVALID_FILE_ATTRIBUTES) {
        LOG_WARN("WinUtils: openFolder target no longer exists: {}", WinUtils::wstringToUtf8(cleanPath));
        return false;
    }
    const bool preIsDir = (preAttrs & FILE_ATTRIBUTE_DIRECTORY) != 0;

    // 统一经 FileManagerLauncher 策略引擎求解（支持 RustyFiles / Arke / Files / DOpus / TotalCmd / 自定义模板）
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
    AllowSetForegroundWindow(ASFW_ANY);

    bool located = false;
    std::wstring watchProc = launchPlan.watchProcessName;
    bool expectCabinet = launchPlan.expectCabinetFolder;

    auto launchThirdPartyPlanDirect = [](const FileManagerLaunchPlan& plan) -> bool {
        const std::wstring cleanExe = FileManagerLauncher::sanitizeExecutablePath(plan.exePath);
        if (cleanExe.empty()) return false;
        const DWORD exeAttrs = GetFileAttributesW(cleanExe.c_str());
        if (exeAttrs != INVALID_FILE_ATTRIBUTES && (exeAttrs & FILE_ATTRIBUTE_DIRECTORY) == 0) {
            std::wstring cmdLine = L"\"" + cleanExe + L"\"";
            if (!plan.args.empty()) {
                cmdLine += L" ";
                cmdLine += plan.args;
            }
            if (launchProcessPreferUnelevated(cleanExe, cmdLine, L"", /*preferUnelevated=*/true)) {
                return true;
            }
            if (WinUtils::isCurrentProcessElevated() &&
                tryCreateProcessDirect(cleanExe, cmdLine, L"", SW_SHOWNORMAL)) {
                return true;
            }
        }
        // WindowsApps 别名等特殊目标回退有界单通道工作队列静默拉起，严禁 detach 游离线程
        const bool onUiThread = MainThreadDispatcher::instance().isOwnerThread();
        const auto waitBudget = std::chrono::milliseconds(
            onUiThread ? kUiShellWaitBudgetMs : kWorkerShellWaitBudgetMs);
        const auto outcome = BoundedShellWorker::instance().runBounded(
            [plan](DWORD&) -> bool {
                return FileManagerLauncher::executePlanSilently(plan);
            },
            waitBudget);
        return outcome.success;
    };

    // Tier 0: 若命中第三方文件管理器策略，优先无 COM 进程外直启
    if (!launchPlan.useNativeShellSelect) {
        const std::filesystem::path targetFs(cleanPath);
        const std::wstring leafName = targetFs.filename().wstring();
        const std::wstring parentDir = targetFs.parent_path().wstring();
        if (ArkeIntegrationClient::shouldUseIntegrationSelect(
                launchPlan.resolvedId, launchPlan.revealInParent, leafName) &&
            !parentDir.empty()) {
            const std::string parentUtf8 = WinUtils::wstringToUtf8(parentDir);
            const std::vector<std::string> selectNames = {WinUtils::wstringToUtf8(leafName)};
            auto tryArkeSelect = [&parentUtf8, &selectNames](HWND hwnd) -> bool {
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
            } else if (launchThirdPartyPlanDirect(launchPlan)) {
                located = true;
                // 通过受控有界工作队列异步补发 Arke 选中消息，不阻塞当前调用方且零 detach
                BoundedShellWorker::instance().enqueueFireAndForget([parentUtf8, selectNames]() {
                    const auto deadline = std::chrono::steady_clock::now() +
                                          std::chrono::milliseconds(kArkeSelectWaitDeadlineMs);
                    int sendAttempts = 0;
                    while (std::chrono::steady_clock::now() < deadline &&
                           sendAttempts < kArkeSelectMaxAttempts) {
                        Sleep(kArkeSelectPollSleepMs);
                        HWND hwnd = ArkeIntegrationClient::findMainWindow();
                        if (hwnd) {
                            ++sendAttempts;
                            if (ArkeIntegrationClient::openFolder(hwnd, parentUtf8, selectNames, /*newTab=*/false)) {
                                if (IsIconic(hwnd)) {
                                    ShowWindow(hwnd, SW_RESTORE);
                                }
                                SetForegroundWindow(hwnd);
                                break;
                            }
                            Sleep(kArkeSelectRetrySleepMs);
                        }
                    }
                });
            }
        } else {
            located = launchThirdPartyPlanDirect(launchPlan);
        }

        if (!located) {
            // 第三方管理器拉起失败时静默安全回退原生 Windows 资源管理器
            watchProc = L"explorer.exe";
            expectCabinet = true;
        }
    }

    // Tier 1 ~ Tier 2: 原生 Windows 资源管理器（纯进程外 CreateProcessWithTokenW/CreateProcessW，
    // 彻底告别 SHParseDisplayName / SHOpenFolderAndSelectItems 在主进程内加载 Shell 扩展 + 游离线程！）
    if (!located) {
        if (!launchPlan.revealInParent) {
            const std::wstring dirArg = L"\"" + cleanPath + L"\"";
            if (launchExplorerOutOfProcess(dirArg, /*preferUnelevated=*/true)) {
                located = true;
            } else {
                LOG_WARN("WinUtils: failed to open directory via explorer.exe, path={}",
                         WinUtils::wstringToUtf8(cleanPath));
            }
        } else {
            const std::wstring selectArg = L"/select,\"" + cleanPath + L"\"";
            if (launchExplorerOutOfProcess(selectArg, /*preferUnelevated=*/true)) {
                located = true;
            } else {
                const std::filesystem::path parent = std::filesystem::path(cleanPath).parent_path();
                if (!parent.empty()) {
                    const std::wstring parentArg = L"\"" + parent.wstring() + L"\"";
                    located = launchExplorerOutOfProcess(parentArg, /*preferUnelevated=*/true);
                }
                if (!located) {
                    LOG_WARN("WinUtils: failed to locate item via explorer.exe, path={}",
                             WinUtils::wstringToUtf8(cleanPath));
                }
            }
        }
    }

    if (located && callerOwnedFg) {
        scheduleForegroundHandOffWatchdog(
            std::move(preExisting), std::move(watchProc), std::move(folderHint), expectCabinet);
    }
    return located;
}

}  // namespace

bool WinUtils::tryResolveLocalLnkDirectoryTarget(const std::wstring& lnkPath,
                                                 std::wstring& outTargetDir) {
    return lnk_detail::parseLocalLnkDirectoryTarget(stripWrappingQuotesW(lnkPath), outTargetDir);
}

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

bool resolveDirectExecutablePath(const std::wstring& cleanTarget,
                                 bool isHttpUrl,
                                 bool isShellUri,
                                 std::wstring& outExePath) {
    outExePath.clear();
    if (cleanTarget.empty() || isHttpUrl || isShellUri) return false;

    const std::filesystem::path p(cleanTarget);
    const std::wstring extLower = WinUtils::toLower(p.extension().wstring());
    const bool hasPathSep = (cleanTarget.find(L'\\') != std::wstring::npos ||
                             cleanTarget.find(L'/') != std::wstring::npos ||
                             (cleanTarget.size() >= 2 && cleanTarget[1] == L':'));
    if (extLower == L".exe" || extLower == L".com" || extLower == L".scr") {
        if (hasPathSep) {
            const DWORD attrs = GetFileAttributesW(cleanTarget.c_str());
            if (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0) {
                outExePath = cleanTarget;
                return true;
            }
            return false;
        }
        wchar_t foundBuf[MAX_PATH * 2]{};
        const DWORD len = SearchPathW(
            nullptr, cleanTarget.c_str(), nullptr,
            static_cast<DWORD>(std::size(foundBuf)), foundBuf, nullptr);
        if (len > 0 && len < std::size(foundBuf)) {
            outExePath.assign(foundBuf, len);
            return true;
        }
    }
    return false;
}

/// 进程外隔离安全启动（彻底废除跨进程 COM IShellDispatch2 与 std::thread::detach() 游离线程）：
///   1. 可执行文件 (.exe/.com/.scr) + 默认/open 动词 -> 管理员态走 Medium IL 令牌降权 CreateProcessWithTokenW，
///      普通态直接 CreateProcessW（< 3ms，绝对零 COM、零第三方 Shell 扩展加载）；
///   2. 文档 / .lnk / URL / shell: URI（无自定义非 open 动词且无额外参数）-> 启动独立进程外 explorer.exe "<target>"
///      （管理员态走令牌降权，普通态直接 CreateProcessW），物理隔离第三方 Shell 扩展并零阻塞；
///   3. 仅当遇到 runas 提权、ERROR_ELEVATION_REQUIRED、特殊 Shell 动词、带参脚本或上述通道失败时，
///      投递到有界单通道常驻 STA 工作队列 (BoundedShellWorker) 执行 ShellExecuteExW，严禁 detach 游离线程。
bool launchShellTargetIsolated(const std::wstring& target,
                               const std::wstring& args,
                               const std::wstring& workingDir,
                               const std::wstring& verb,
                               bool preferUnelevated,
                               bool suppressUiErrors,
                               bool hasExplicitWorkingDir = false) {
    const std::wstring cleanTarget = stripWrappingQuotesW(target);
    if (cleanTarget.empty()) return false;

    const bool callerOwnedFg = isCurrentProcessHoldingForeground();
    const std::wstring assocExeLower = WinUtils::resolveShellTargetAssociatedExe(cleanTarget, args);
    const std::wstring titleHintLower = WinUtils::extractShellTargetTitleHint(cleanTarget, args);
    const bool isHttpUrl = startsWithAsciiCaseInsensitiveW(cleanTarget, L"http://") ||
                           startsWithAsciiCaseInsensitiveW(cleanTarget, L"https://");
    const bool isShellUri = startsWithAsciiCaseInsensitiveW(cleanTarget, L"shell:");
    const DWORD targetAttrs = (!isHttpUrl && !isShellUri)
        ? GetFileAttributesW(cleanTarget.c_str())
        : INVALID_FILE_ATTRIBUTES;
    const bool isFolderTarget =
        (targetAttrs != INVALID_FILE_ATTRIBUTES && (targetAttrs & FILE_ATTRIBUTE_DIRECTORY) != 0);

    std::unordered_set<HWND> preExisting = callerOwnedFg
        ? snapshotExternalTopLevelWindows()
        : std::unordered_set<HWND>{};
    grantForegroundPermissionForLaunch(assocExeLower, callerOwnedFg);
    AllowSetForegroundWindow(ASFW_ANY);

    const bool isDefaultOrOpenVerb = verb.empty() || _wcsicmp(verb.c_str(), L"open") == 0;
    bool launched = false;
    DWORD lastErr = ERROR_SUCCESS;

    if (isDefaultOrOpenVerb) {
        std::wstring directExe;
        if (resolveDirectExecutablePath(cleanTarget, isHttpUrl, isShellUri, directExe)) {
            std::wstring cmdLine = L"\"" + directExe + L"\"";
            if (!args.empty()) {
                cmdLine += L" ";
                cmdLine += args;
            }
            if (launchProcessPreferUnelevated(directExe, cmdLine, workingDir, preferUnelevated, &lastErr)) {
                launched = true;
            }
        } else if (args.empty() &&
                   !hasExplicitWorkingDir &&
                   cleanTarget.find(L'"') == std::wstring::npos) {
            // 对 URL / shell: URI / 已确认存在的本地文档或快捷方式，交由独立进程外 explorer.exe 执行关联打开
            const bool localFileExists = (targetAttrs != INVALID_FILE_ATTRIBUTES);
            if (isHttpUrl || isShellUri || localFileExists) {
                const std::wstring explorerArg = L"\"" + cleanTarget + L"\"";
                if (launchExplorerOutOfProcess(explorerArg, preferUnelevated)) {
                    launched = true;
                }
            }
        }
    }

    if (!launched) {
        bool handledOutOfProcess = false;
        if (OutOfProcessShellWorker::isWorkerBinaryAvailable()) {
            ShellExecuteJobSpec spec{};
            spec.file = cleanTarget;
            spec.args = args;
            spec.workingDir = workingDir;
            spec.verb = verb;
            spec.preferUnelevated = preferUnelevated;
            spec.suppressUiErrors = suppressUiErrors;
            spec.timeoutMs = 4500u;
            const auto oopRes = OutOfProcessShellWorker::executeShellTargetOutOfProcess(spec);
            if (oopRes.workerSpawned) {
                handledOutOfProcess = true;
                if (!oopRes.completedInTime) {
                    LOG_WARN("WinUtils: out-of-process shell worker exceeded wait budget for {}",
                             WinUtils::wstringToUtf8(cleanTarget));
                    launched = true;
                } else {
                    launched = oopRes.success;
                    lastErr = oopRes.lastError;
                }
            }
        }

        if (!handledOutOfProcess) {
            const bool onUiThread = MainThreadDispatcher::instance().isOwnerThread();
            const auto waitBudget = std::chrono::milliseconds(
                onUiThread ? kUiShellWaitBudgetMs : kWorkerShellWaitBudgetMs);

            const auto outcome = BoundedShellWorker::instance().runBounded(
                [cleanTarget, args, workingDir, verb, suppressUiErrors](DWORD& outErr) -> bool {
                    AllowSetForegroundWindow(ASFW_ANY);
                    SHELLEXECUTEINFOW sei{};
                    sei.cbSize = sizeof(sei);
                    sei.fMask = SEE_MASK_ASYNCOK | (suppressUiErrors ? SEE_MASK_FLAG_NO_UI : 0u);
                    sei.lpVerb = verb.empty() ? nullptr : verb.c_str();
                    sei.lpFile = cleanTarget.c_str();
                    sei.lpParameters = args.empty() ? nullptr : args.c_str();
                    sei.lpDirectory = workingDir.empty() ? nullptr : workingDir.c_str();
                    sei.nShow = SW_SHOWNORMAL;
                    if (ShellExecuteExW(&sei) != FALSE) {
                        return true;
                    }
                    outErr = GetLastError();
                    return false;
                },
                waitBudget);

            if (outcome.queueFull) {
                LOG_WARN("WinUtils: bounded shell worker queue saturated (limit={}), rejecting target={}",
                         kBoundedShellQueueMaxDepth, WinUtils::wstringToUtf8(cleanTarget));
                return false;
            }
            if (!outcome.completedInTime) {
                LOG_WARN("WinUtils: bounded shell worker exceeded {}ms wait budget on {} thread for {}",
                         waitBudget.count(), onUiThread ? "UI" : "worker", WinUtils::wstringToUtf8(cleanTarget));
                launched = true;
            } else {
                launched = outcome.success;
                lastErr = outcome.lastError;
            }
        }
    }

    if (launched) {
        if (callerOwnedFg) {
            scheduleForegroundHandOffWatchdog(
                std::move(preExisting), assocExeLower, titleHintLower, isFolderTarget);
        }
        return true;
    }

    LOG_WARN("WinUtils: isolated shell launch failed, error={}, target={}",
             lastErr, WinUtils::wstringToUtf8(cleanTarget));
    return false;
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
        // 仅对含路径分隔符或盘符的显式本地路径做存在性与目录路由预检；裸程序名（如 notepad.exe）交由 PATH/Shell 解析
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
            if (args.empty()) {
                std::wstring resolvedLnkDir;
                if (tryResolveLocalLnkDirectoryTarget(trimmed, resolvedLnkDir)) {
                    return openDirectory(resolvedLnkDir);
                }
            }
        }
    }

    const bool hasExplicitWorkingDir = !workingDir.empty();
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

    return launchShellTargetIsolated(
        trimmed,
        args,
        effectiveDir,
        isShellUri ? L"" : L"open",
        /*preferUnelevated=*/true,
        /*suppressUiErrors=*/true,
        hasExplicitWorkingDir);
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
        // 指向本地目录的无参 .lnk 快捷方式（如 Chosen.lnk -> D:\Chosen）纯二进制解析直达 openDirectory
        std::wstring resolvedLnkDir;
        if (tryResolveLocalLnkDirectoryTarget(trimmed, resolvedLnkDir)) {
            return openDirectory(resolvedLnkDir);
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
    return launchShellTargetIsolated(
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
    return launchShellTargetIsolated(
        L"notepad.exe",
        args,
        L"",
        L"open",
        /*preferUnelevated=*/true,
        /*suppressUiErrors=*/true);
}

bool WinUtils::openFileAsAdmin(const std::wstring& filePath) {
    if (filePath.empty()) return false;
    return launchShellTargetIsolated(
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
    if (OutOfProcessShellWorker::isWorkerBinaryAvailable()) {
        if (OutOfProcessShellWorker::showFilePropertiesOutOfProcess(filePath)) {
            return true;
        }
    }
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

}  // namespace tools3000::core
