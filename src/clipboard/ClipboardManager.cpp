// ─────────────────────────────────────────────────────────────────────────────
// ClipboardManager.cpp — 原生 Win32 事件驱动剪贴板监听与 Rust 持久化内核集成
// ─────────────────────────────────────────────────────────────────────────────

#include "clipboard/ClipboardManager.h"
#include "clipboard/ClipboardRustFfi.h"
#include "common/SafePathProbe.h"

extern "C" char* t3k_clip_query_json_v2(
    const char* query_utf8,
    const char* filter_kind_utf8,
    const char* group_id_utf8,
    uint32_t limit,
    uint32_t offset,
    int32_t exclude_pinned);
extern "C" int32_t t3k_clip_touch_item(void* handle, uint64_t id, uint64_t now_ms);
extern "C" void t3k_clip_set_dedup_enabled(int32_t enabled);

#include "core/backup/ConfigBackupService.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/stats/StatsManager.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <objbase.h>
#include <shellapi.h>
#include <shlobj.h>
#include <tlhelp32.h>
#include <wincodec.h>
#include <winver.h>
#include <wrl/client.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cwctype>
#include <fstream>
#include <memory>
#include <sstream>

using Microsoft::WRL::ComPtr;

namespace tools3000::clipboard {

namespace {

constexpr const wchar_t* kListenerWndClass = L"Tools3000_ClipboardListenerMsgOnly";
constexpr size_t kMaxPendingQueueItems = 16;

std::string toLowerAscii(std::string_view sv) {
    std::string out(sv);
    std::transform(out.begin(), out.end(), out.begin(), [](unsigned char c) {
        return static_cast<char>(std::tolower(c));
    });
    return out;
}

std::string trimAscii(std::string_view sv) {
    size_t s = 0;
    while (s < sv.size() && std::isspace(static_cast<unsigned char>(sv[s]))) ++s;
    size_t e = sv.size();
    while (e > s && std::isspace(static_cast<unsigned char>(sv[e - 1]))) --e;
    return std::string(sv.substr(s, e - s));
}

struct ProcessIdentity {
    std::string exeName;
    std::wstring exePath;
};

ProcessIdentity queryProcessInfoFromHwnd(HWND hwnd) {
    ProcessIdentity info{};
    if (!hwnd || !IsWindow(hwnd)) return info;
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (pid == 0) return info;
    HANDLE hProc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!hProc) return info;
    wchar_t pathBuf[MAX_PATH * 2]{};
    DWORD len = static_cast<DWORD>(std::size(pathBuf));
    if (QueryFullProcessImageNameW(hProc, 0, pathBuf, &len) && len > 0) {
        info.exePath.assign(pathBuf, len);
        const std::filesystem::path p(info.exePath);
        info.exeName = tools3000::core::WinUtils::wstringToUtf8(p.filename().wstring());
    }
    CloseHandle(hProc);
    return info;
}

std::string queryProcessExeNameFromHwnd(HWND hwnd) {
    return queryProcessInfoFromHwnd(hwnd).exeName;
}

std::string stripExeExtension(std::string_view raw) {
    std::string s = trimAscii(raw);
    if (s.size() > 4) {
        const std::string tail = toLowerAscii(std::string_view(s).substr(s.size() - 4));
        if (tail == ".exe") {
            s.resize(s.size() - 4);
        }
    }
    return s;
}

bool isGenericPlaceholderAppName(std::string_view lowerName) {
    static constexpr std::array<std::string_view, 21> kPlaceholders = {
        "application", "launcher", "executable", "windows executable",
        "host process", "host process for windows services", "client",
        "main", "app", "program", "bootstrap", "bootstrapper", "stub",
        "installer", "setup", "service", "runtime", "utility",
        "console", "(null)", "todo"
    };
    for (const auto item : kPlaceholders) {
        if (lowerName == item) return true;
    }
    return false;
}

bool isGenericWindowsOsProductName(std::string_view lowerName) {
    return lowerName.find("windows") != std::string_view::npos &&
           lowerName.find("operating system") != std::string_view::npos;
}

std::string cleanVersionAppName(std::string_view raw, std::string_view exeName) {
    std::string s = trimAscii(raw);
    if (s.empty() || s.size() > 64) return {};

    // 剥离尾部常见架构冗余标记，如 " (64-bit)" / " (32-bit)" / " x64"
    static constexpr std::array<std::string_view, 4> kArchSuffixes = {
        " (64-bit)", " (32-bit)", " x64", " x86"
    };
    const std::string lowerInit = toLowerAscii(s);
    for (const auto suf : kArchSuffixes) {
        if (lowerInit.size() > suf.size() &&
            lowerInit.compare(lowerInit.size() - suf.size(), suf.size(), suf) == 0) {
            s.resize(s.size() - suf.size());
            s = trimAscii(s);
            break;
        }
    }
    if (s.empty()) return {};

    const std::string lower = toLowerAscii(s);
    if (isGenericPlaceholderAppName(lower)) return {};

    // 若版本串与原 .exe 文件名完全一致，则去掉 .exe 保持整洁
    if (!exeName.empty() && lower == toLowerAscii(trimAscii(exeName))) {
        return stripExeExtension(s);
    }
    return s;
}

void extractExeVersionNames(
    const std::wstring& exePath,
    std::string& outFileDesc,
    std::string& outProdName) {
    outFileDesc.clear();
    outProdName.clear();
    if (exePath.empty()) return;
    namespace sp = tools3000::common::safe_path;
    sp::SafeProbeOptions probeOpts{};
    probeOpts.timeoutMs = 150u;
    probeOpts.blockCloudPlaceholder = true;
    const sp::SafePathProbeResult probe = sp::probePathSafe(exePath, probeOpts);
    if (!probe.isAccessibleFile()) {
        return;
    }
    const std::wstring& safeExePath = probe.resolvedPath.empty() ? exePath : probe.resolvedPath;

    DWORD dummyHandle = 0;
    const DWORD infoSize = GetFileVersionInfoSizeW(safeExePath.c_str(), &dummyHandle);
    if (infoSize == 0 || infoSize > 4u * 1024u * 1024u) {
        return;
    }

    std::vector<BYTE> buffer(infoSize);
    if (!GetFileVersionInfoW(safeExePath.c_str(), 0, infoSize, buffer.data())) {
        return;
    }

    struct LangCodePage {
        WORD language;
        WORD codePage;
    };
    std::vector<std::wstring> prefixes;
    auto addPrefix = [&](WORD lang, WORD cp) {
        wchar_t buf[64]{};
        std::swprintf(buf, std::size(buf), L"\\StringFileInfo\\%04x%04x\\", lang, cp);
        const std::wstring p(buf);
        if (std::find(prefixes.begin(), prefixes.end(), p) == prefixes.end()) {
            prefixes.push_back(p);
        }
    };

    // 优先系统当前 UI 语言，再依次尝试 PE 自带 Translation 表与通用中英文代码页
    const LANGID uiLang = GetUserDefaultUILanguage();
    if (uiLang != 0) {
        addPrefix(uiLang, 0x04B0);
    }

    LangCodePage* translations = nullptr;
    UINT transBytes = 0;
    if (VerQueryValueW(buffer.data(), L"\\VarFileInfo\\Translation",
                       reinterpret_cast<LPVOID*>(&translations), &transBytes) &&
        translations != nullptr && transBytes >= sizeof(LangCodePage)) {
        const size_t count = (std::min<size_t>)(transBytes / sizeof(LangCodePage), 6u);
        for (size_t i = 0; i < count; ++i) {
            addPrefix(translations[i].language, translations[i].codePage);
        }
    }
    addPrefix(0x0804, 0x04B0);
    addPrefix(0x0409, 0x04B0);
    addPrefix(0x0409, 0x04E4);

    auto queryString = [&](const wchar_t* field) -> std::string {
        for (const auto& prefix : prefixes) {
            const std::wstring query = prefix + field;
            wchar_t* strPtr = nullptr;
            UINT strLen = 0;
            if (VerQueryValueW(buffer.data(), query.c_str(),
                               reinterpret_cast<LPVOID*>(&strPtr), &strLen) &&
                strPtr != nullptr && strLen > 0) {
                std::wstring val(strPtr);
                while (!val.empty() && std::iswspace(val.back())) val.pop_back();
                if (!val.empty()) {
                    return tools3000::core::WinUtils::wstringToUtf8(val);
                }
            }
        }
        return {};
    };

    outFileDesc = queryString(L"FileDescription");
    outProdName = queryString(L"ProductName");
}

bool isExistingRegularFile(const std::wstring& path) {
    if (path.empty()) return false;
    namespace sp = tools3000::common::safe_path;
    sp::SafeProbeOptions probeOpts{};
    probeOpts.timeoutMs = 150u;
    probeOpts.blockCloudPlaceholder = true;
    return sp::probePathSafe(path, probeOpts).isAccessibleFile();
}

std::wstring queryAppPathsRegistry(const std::wstring& exeNameW) {
    if (exeNameW.empty()) return {};
    const std::wstring subKey = L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\" + exeNameW;
    const std::array<HKEY, 2> kRoots = {HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    for (HKEY root : kRoots) {
        HKEY hKey = nullptr;
        if (RegOpenKeyExW(root, subKey.c_str(), 0, KEY_READ, &hKey) != ERROR_SUCCESS) {
            continue;
        }
        wchar_t rawBuf[MAX_PATH * 2]{};
        DWORD bytes = sizeof(rawBuf) - sizeof(wchar_t);
        DWORD type = 0;
        const LONG rc = RegQueryValueExW(hKey, nullptr, nullptr, &type,
                                         reinterpret_cast<LPBYTE>(rawBuf), &bytes);
        RegCloseKey(hKey);
        if (rc != ERROR_SUCCESS || (type != REG_SZ && type != REG_EXPAND_SZ)) {
            continue;
        }
        std::wstring candidate(rawBuf);
        while (!candidate.empty() && std::iswspace(candidate.front())) candidate.erase(candidate.begin());
        while (!candidate.empty() && std::iswspace(candidate.back())) candidate.pop_back();
        if (candidate.size() >= 2 && candidate.front() == L'"' && candidate.back() == L'"') {
            candidate = candidate.substr(1, candidate.size() - 2);
        }
        if (type == REG_EXPAND_SZ || candidate.find(L'%') != std::wstring::npos) {
            wchar_t expanded[MAX_PATH * 2]{};
            const DWORD expLen = ExpandEnvironmentStringsW(candidate.c_str(), expanded, static_cast<DWORD>(std::size(expanded)));
            if (expLen > 0 && expLen < std::size(expanded)) {
                candidate.assign(expanded);
            }
        }
        if (isExistingRegularFile(candidate)) {
            return candidate;
        }
    }
    return {};
}

/// 批量为历史记录中尚未缓存的进程名查找真实可执行路径（单次进程快照共享复用，零重复系统调用）
std::unordered_map<std::string, std::wstring> resolveProcessPathsBatch(
    const std::vector<std::string>& missingKeys) {
    std::unordered_map<std::string, std::wstring> resolved;
    if (missingKeys.empty()) return resolved;

    std::unordered_set<std::string> pending(missingKeys.begin(), missingKeys.end());

    // 1. 先检查自身主程序路径
    wchar_t selfBuf[MAX_PATH * 2]{};
    const DWORD selfLen = GetModuleFileNameW(nullptr, selfBuf, static_cast<DWORD>(std::size(selfBuf)));
    if (selfLen > 0 && selfLen < std::size(selfBuf)) {
        const std::wstring selfPath(selfBuf, selfLen);
        const std::string selfKey = toLowerAscii(
            tools3000::core::WinUtils::wstringToUtf8(std::filesystem::path(selfPath).filename().wstring()));
        if (pending.erase(selfKey) > 0 && isExistingRegularFile(selfPath)) {
            resolved[selfKey] = selfPath;
        }
    }

    // 2. 单次扫描当前活动进程快照，快速命中微信、Edge、Chrome、VS Code 等常见运行中来源应用
    if (!pending.empty()) {
        HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if (snap != INVALID_HANDLE_VALUE) {
            PROCESSENTRY32W pe{};
            pe.dwSize = sizeof(pe);
            if (Process32FirstW(snap, &pe)) {
                do {
                    const std::string procKey = toLowerAscii(
                        tools3000::core::WinUtils::wstringToUtf8(pe.szExeFile));
                    if (pending.find(procKey) == pending.end()) {
                        continue;
                    }
                    HANDLE hProc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pe.th32ProcessID);
                    if (!hProc) continue;
                    wchar_t imgBuf[MAX_PATH * 2]{};
                    DWORD imgLen = static_cast<DWORD>(std::size(imgBuf));
                    if (QueryFullProcessImageNameW(hProc, 0, imgBuf, &imgLen) && imgLen > 0) {
                        const std::wstring imgPath(imgBuf, imgLen);
                        if (isExistingRegularFile(imgPath)) {
                            resolved[procKey] = imgPath;
                            pending.erase(procKey);
                        }
                    }
                    CloseHandle(hProc);
                } while (!pending.empty() && Process32NextW(snap, &pe));
            }
            CloseHandle(snap);
        }
    }

    // 3. 回退查 App Paths 注册表与 Windows / System32 标准目录
    if (!pending.empty()) {
        wchar_t sysDirBuf[MAX_PATH]{};
        wchar_t winDirBuf[MAX_PATH]{};
        const UINT sysLen = GetSystemDirectoryW(sysDirBuf, static_cast<UINT>(std::size(sysDirBuf)));
        const UINT winLen = GetWindowsDirectoryW(winDirBuf, static_cast<UINT>(std::size(winDirBuf)));
        const std::filesystem::path sysDir(sysLen > 0 ? std::wstring(sysDirBuf, sysLen) : L"");
        const std::filesystem::path winDir(winLen > 0 ? std::wstring(winDirBuf, winLen) : L"");

        for (const auto& key : pending) {
            const std::wstring exeW = tools3000::core::WinUtils::utf8ToWstring(key);
            if (exeW.empty() || exeW.find(L'\\') != std::wstring::npos || exeW.find(L'/') != std::wstring::npos) {
                continue;
            }
            std::wstring found = queryAppPathsRegistry(exeW);
            if (found.empty() && !sysDir.empty()) {
                const auto p = (sysDir / exeW).wstring();
                if (isExistingRegularFile(p)) found = p;
            }
            if (found.empty() && !winDir.empty()) {
                const auto p = (winDir / exeW).wstring();
                if (isExistingRegularFile(p)) found = p;
            }
            if (!found.empty()) {
                resolved[key] = std::move(found);
            }
        }
    }

    return resolved;
}

SourceAppMetadata extractSourceAppMetadataFromPath(
    const std::string& processExeName,
    const std::wstring& exePath) {
    SourceAppMetadata meta{};
    if (!isExistingRegularFile(exePath)) {
        return meta;
    }
    std::string fileDesc;
    std::string prodName;
    extractExeVersionNames(exePath, fileDesc, prodName);
    meta.displayName = ClipboardManager::normalizeFriendlyAppName(fileDesc, prodName, processExeName);
    meta.iconDataUrl = tools3000::core::WinUtils::getFileTypeIconBase64(L".exe", false, exePath);
    meta.exePath = tools3000::core::WinUtils::wstringToUtf8(exePath);
    return meta;
}

std::string consumeRustJsonString(char* raw) {
    if (!raw) return {};
    std::string s(raw);
    t3k_clip_free_string(raw);
    return s;
}

std::filesystem::path resolveDefaultClipboardDataDir() {
    auto dir = tools3000::core::WinUtils::getAppDataDirectory() / L"clipboard";
    std::error_code ec;
    std::filesystem::create_directories(dir, ec);
    return dir;
}

/// 将 CF_DIB / CF_DIBV5 字节块通过 WIC 无损编码为 PNG 并返回宽高（运行于后台工作线程）
bool encodeDibToPngBytes(
    const std::vector<uint8_t>& dibBytes,
    std::vector<uint8_t>& outPng,
    uint32_t& outWidth,
    uint32_t& outHeight) {
    outPng.clear();
    outWidth = 0;
    outHeight = 0;
    if (dibBytes.size() < sizeof(BITMAPINFOHEADER)) return false;

    const auto* bih = reinterpret_cast<const BITMAPINFOHEADER*>(dibBytes.data());
    if (bih->biSize < sizeof(BITMAPINFOHEADER) || bih->biSize > dibBytes.size()) return false;

    // 组装标准内存 BMP (BITMAPFILEHEADER + DIB) 交给 WIC 解码器，完整兼容 BI_RGB / BI_BITFIELDS / 32bpp Alpha / 24bpp / 8bpp 调色板
    DWORD colorTableBytes = 0;
    if (bih->biBitCount <= 8) {
        const DWORD colors = (bih->biClrUsed != 0) ? bih->biClrUsed : (1u << bih->biBitCount);
        colorTableBytes = colors * sizeof(RGBQUAD);
    } else if (bih->biCompression == BI_BITFIELDS && bih->biSize == sizeof(BITMAPINFOHEADER)) {
        colorTableBytes = 3 * sizeof(DWORD);
    }

    BITMAPFILEHEADER bfh{};
    bfh.bfType = 0x4D42; // "BM"
    bfh.bfOffBits = static_cast<DWORD>(sizeof(BITMAPFILEHEADER) + bih->biSize + colorTableBytes);
    bfh.bfSize = static_cast<DWORD>(sizeof(BITMAPFILEHEADER) + dibBytes.size());
    if (bfh.bfOffBits > bfh.bfSize) {
        bfh.bfOffBits = static_cast<DWORD>(sizeof(BITMAPFILEHEADER) + bih->biSize);
    }

    std::vector<uint8_t> bmpBuf;
    bmpBuf.resize(sizeof(BITMAPFILEHEADER) + dibBytes.size());
    std::memcpy(bmpBuf.data(), &bfh, sizeof(BITMAPFILEHEADER));
    std::memcpy(bmpBuf.data() + sizeof(BITMAPFILEHEADER), dibBytes.data(), dibBytes.size());

    ComPtr<IWICImagingFactory> factory;
    if (FAILED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(factory.GetAddressOf())))) {
        return false;
    }

    ComPtr<IWICStream> inStream;
    if (FAILED(factory->CreateStream(inStream.GetAddressOf()))) return false;
    if (FAILED(inStream->InitializeFromMemory(bmpBuf.data(), static_cast<DWORD>(bmpBuf.size())))) return false;

    ComPtr<IWICBitmapDecoder> decoder;
    if (FAILED(factory->CreateDecoderFromStream(
            inStream.Get(), nullptr, WICDecodeMetadataCacheOnDemand, decoder.GetAddressOf()))) {
        return false;
    }
    ComPtr<IWICBitmapFrameDecode> frame;
    if (FAILED(decoder->GetFrame(0, frame.GetAddressOf()))) return false;
    if (FAILED(frame->GetSize(&outWidth, &outHeight)) || outWidth == 0 || outHeight == 0) return false;

    ComPtr<IStream> memOut;
    if (FAILED(CreateStreamOnHGlobal(nullptr, TRUE, memOut.GetAddressOf()))) return false;

    ComPtr<IWICBitmapEncoder> encoder;
    if (FAILED(factory->CreateEncoder(GUID_ContainerFormatPng, nullptr, encoder.GetAddressOf()))) return false;
    if (FAILED(encoder->Initialize(memOut.Get(), WICBitmapEncoderNoCache))) return false;

    ComPtr<IWICBitmapFrameEncode> frameEnc;
    if (FAILED(encoder->CreateNewFrame(frameEnc.GetAddressOf(), nullptr))) return false;
    if (FAILED(frameEnc->Initialize(nullptr))) return false;
    if (FAILED(frameEnc->WriteSource(frame.Get(), nullptr))) return false;
    if (FAILED(frameEnc->Commit())) return false;
    if (FAILED(encoder->Commit())) return false;

    HGLOBAL hMem = nullptr;
    if (FAILED(GetHGlobalFromStream(memOut.Get(), &hMem)) || !hMem) return false;
    const SIZE_T sz = GlobalSize(hMem);
    if (sz == 0) return false;
    const void* locked = GlobalLock(hMem);
    if (!locked) return false;
    outPng.resize(sz);
    std::memcpy(outPng.data(), locked, sz);
    GlobalUnlock(hMem);
    return !outPng.empty();
}

/// 读取 PNG 尺寸（验证 PNG 有效性并提取宽高）
bool probePngDimensions(const std::vector<uint8_t>& pngBytes, uint32_t& outW, uint32_t& outH) noexcept {
    outW = 0;
    outH = 0;
    static constexpr uint8_t kPngSig[8] = {0x89, 'P', 'N', 'G', 0x0D, 0x0A, 0x1A, 0x0A};
    if (pngBytes.size() < 24 || std::memcmp(pngBytes.data(), kPngSig, 8) != 0) return false;
    if (std::memcmp(pngBytes.data() + 12, "IHDR", 4) != 0) return false;
    auto be32 = [&](size_t off) -> uint32_t {
        return (static_cast<uint32_t>(pngBytes[off]) << 24) |
               (static_cast<uint32_t>(pngBytes[off + 1]) << 16) |
               (static_cast<uint32_t>(pngBytes[off + 2]) << 8) |
               static_cast<uint32_t>(pngBytes[off + 3]);
    };
    outW = be32(16);
    outH = be32(20);
    return outW > 0 && outH > 0;
}

/// 为高清大图生成轻量 JPEG 列表缩略图（长边 <= maxEdgePx，质量 0.80），避免列表解码多张 4K PNG 导致内存飙升
bool encodePngToThumbnailJpeg(
    const std::vector<uint8_t>& pngBytes,
    uint32_t maxEdgePx,
    std::vector<uint8_t>& outJpeg) {
    outJpeg.clear();
    if (pngBytes.empty() || maxEdgePx < 32) return false;

    ComPtr<IWICImagingFactory> factory;
    if (FAILED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(factory.GetAddressOf())))) {
        return false;
    }

    ComPtr<IWICStream> inStream;
    if (FAILED(factory->CreateStream(inStream.GetAddressOf()))) return false;
    if (FAILED(inStream->InitializeFromMemory(
            const_cast<BYTE*>(pngBytes.data()), static_cast<DWORD>(pngBytes.size())))) {
        return false;
    }

    ComPtr<IWICBitmapDecoder> decoder;
    if (FAILED(factory->CreateDecoderFromStream(
            inStream.Get(), nullptr, WICDecodeMetadataCacheOnDemand, decoder.GetAddressOf()))) {
        return false;
    }
    ComPtr<IWICBitmapFrameDecode> frame;
    if (FAILED(decoder->GetFrame(0, frame.GetAddressOf()))) return false;

    UINT srcW = 0;
    UINT srcH = 0;
    if (FAILED(frame->GetSize(&srcW, &srcH)) || srcW == 0 || srcH == 0) return false;
    if (srcW <= maxEdgePx && srcH <= maxEdgePx) return false;

    const double scale = static_cast<double>(maxEdgePx) / static_cast<double>(std::max(srcW, srcH));
    const UINT dstW = std::max<UINT>(1u, static_cast<UINT>(std::lround(srcW * scale)));
    const UINT dstH = std::max<UINT>(1u, static_cast<UINT>(std::lround(srcH * scale)));

    ComPtr<IWICBitmapScaler> scaler;
    if (FAILED(factory->CreateBitmapScaler(scaler.GetAddressOf()))) return false;
    if (FAILED(scaler->Initialize(frame.Get(), dstW, dstH, WICBitmapInterpolationModeFant))) {
        return false;
    }

    ComPtr<IWICFormatConverter> converter;
    if (FAILED(factory->CreateFormatConverter(converter.GetAddressOf()))) return false;
    if (FAILED(converter->Initialize(
            scaler.Get(), GUID_WICPixelFormat24bppBGR, WICBitmapDitherTypeNone,
            nullptr, 0.0, WICBitmapPaletteTypeCustom))) {
        return false;
    }

    ComPtr<IStream> memOut;
    if (FAILED(CreateStreamOnHGlobal(nullptr, TRUE, memOut.GetAddressOf()))) return false;

    ComPtr<IWICBitmapEncoder> encoder;
    if (FAILED(factory->CreateEncoder(GUID_ContainerFormatJpeg, nullptr, encoder.GetAddressOf()))) {
        return false;
    }
    if (FAILED(encoder->Initialize(memOut.Get(), WICBitmapEncoderNoCache))) return false;

    ComPtr<IWICBitmapFrameEncode> frameEnc;
    ComPtr<IPropertyBag2> props;
    if (FAILED(encoder->CreateNewFrame(frameEnc.GetAddressOf(), props.GetAddressOf()))) return false;
    if (props) {
        PROPBAG2 option{};
        option.pstrName = const_cast<LPOLESTR>(L"ImageQuality");
        VARIANT quality;
        VariantInit(&quality);
        quality.vt = VT_R4;
        quality.fltVal = 0.80f;
        (void)props->Write(1, &option, &quality);
    }
    if (FAILED(frameEnc->Initialize(props.Get()))) return false;
    if (FAILED(frameEnc->SetSize(dstW, dstH))) return false;
    WICPixelFormatGUID dstFmt = GUID_WICPixelFormat24bppBGR;
    (void)frameEnc->SetPixelFormat(&dstFmt);
    if (FAILED(frameEnc->WriteSource(converter.Get(), nullptr))) return false;
    if (FAILED(frameEnc->Commit())) return false;
    if (FAILED(encoder->Commit())) return false;

    HGLOBAL hMem = nullptr;
    if (FAILED(GetHGlobalFromStream(memOut.Get(), &hMem)) || !hMem) return false;
    const SIZE_T sz = GlobalSize(hMem);
    if (sz == 0) return false;
    const void* locked = GlobalLock(hMem);
    if (!locked) return false;
    outJpeg.resize(sz);
    std::memcpy(outJpeg.data(), locked, sz);
    GlobalUnlock(hMem);
    return !outJpeg.empty();
}

/// 使用 WIC 将本地 PNG 文件解码为 24bpp 白底合成底向上 DIB 字节块，供无损写回剪贴板 CF_DIB / CF_BITMAP
bool readFileBytesFast(const std::filesystem::path& filePath, std::vector<uint8_t>& outBytes) {
    outBytes.clear();
    std::error_code ec;
    const auto sz = std::filesystem::file_size(filePath, ec);
    if (ec || sz == 0 || sz > 128ULL * 1024ULL * 1024ULL) {
        return false;
    }
    std::ifstream ifs(filePath, std::ios::binary);
    if (!ifs) return false;
    outBytes.resize(static_cast<size_t>(sz));
    ifs.read(reinterpret_cast<char*>(outBytes.data()), static_cast<std::streamsize>(sz));
    if (ifs.gcount() != static_cast<std::streamsize>(sz)) {
        outBytes.clear();
        return false;
    }
    return true;
}

bool isOpaqueWicPixelFormat(const WICPixelFormatGUID& fmt) noexcept {
    return IsEqualGUID(fmt, GUID_WICPixelFormat24bppBGR) ||
           IsEqualGUID(fmt, GUID_WICPixelFormat24bppRGB) ||
           IsEqualGUID(fmt, GUID_WICPixelFormat32bppBGR) ||
           IsEqualGUID(fmt, GUID_WICPixelFormat32bppRGB) ||
           IsEqualGUID(fmt, GUID_WICPixelFormat8bppGray) ||
           IsEqualGUID(fmt, GUID_WICPixelFormat16bppBGR555) ||
           IsEqualGUID(fmt, GUID_WICPixelFormat16bppBGR565) ||
           IsEqualGUID(fmt, GUID_WICPixelFormat48bppRGB) ||
           IsEqualGUID(fmt, GUID_WICPixelFormat48bppBGR) ||
           IsEqualGUID(fmt, GUID_WICPixelFormat16bppGray);
}

bool decodePngBytesTo24bppDibImpl(
    const std::vector<uint8_t>& rawPng,
    std::vector<uint8_t>& outDib) {
    outDib.clear();
    if (rawPng.empty()) return false;

    const HRESULT comHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    const bool comOwned = SUCCEEDED(comHr);
    struct ComUninitGuard {
        bool owned = false;
        ~ComUninitGuard() { if (owned) CoUninitialize(); }
    } comGuard{comOwned};

    ComPtr<IWICImagingFactory> factory;
    if (FAILED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(factory.GetAddressOf())))) {
        return false;
    }

    ComPtr<IWICStream> stream;
    if (FAILED(factory->CreateStream(stream.GetAddressOf()))) return false;
    if (FAILED(stream->InitializeFromMemory(
            const_cast<BYTE*>(rawPng.data()), static_cast<DWORD>(rawPng.size())))) {
        return false;
    }

    ComPtr<IWICBitmapDecoder> decoder;
    if (FAILED(factory->CreateDecoderFromStream(
            stream.Get(), nullptr, WICDecodeMetadataCacheOnDemand, decoder.GetAddressOf()))) {
        return false;
    }
    ComPtr<IWICBitmapFrameDecode> frame;
    if (FAILED(decoder->GetFrame(0, frame.GetAddressOf()))) return false;

    UINT w = 0, h = 0;
    if (FAILED(frame->GetSize(&w, &h)) || w == 0 || h == 0) return false;

    // 24 位白底合成底向上 (bottom-up) CF_DIB：体积比 32 位减小 25%，彻底消除透明 PNG 粘贴至微信/Office 出现黑边
    const size_t dstRowBytes = static_cast<size_t>(w) * 3u;
    const size_t dstStride = (dstRowBytes + 3u) & ~3u;
    const size_t dstPixelBytes = dstStride * static_cast<size_t>(h);
    if (dstPixelBytes == 0 || dstPixelBytes > static_cast<size_t>((std::numeric_limits<DWORD>::max)())) {
        return false;
    }

    BITMAPINFOHEADER bih{};
    bih.biSize = sizeof(BITMAPINFOHEADER);
    bih.biWidth = static_cast<LONG>(w);
    bih.biHeight = static_cast<LONG>(h);
    bih.biPlanes = 1;
    bih.biBitCount = 24;
    bih.biCompression = BI_RGB;
    bih.biSizeImage = static_cast<DWORD>(dstPixelBytes);

    WICPixelFormatGUID srcPixelFmt{};
    const bool opaqueFastPath =
        SUCCEEDED(frame->GetPixelFormat(&srcPixelFmt)) && isOpaqueWicPixelFormat(srcPixelFmt);

    if (opaqueFastPath) {
        // 不透明截图（99% 桌面截图场景）零分支快路径：直接 WIC 转 24bppBGR 后按行 memcpy 上下翻转
        ComPtr<IWICBitmapSource> src24;
        if (IsEqualGUID(srcPixelFmt, GUID_WICPixelFormat24bppBGR)) {
            src24 = frame;
        } else {
            ComPtr<IWICFormatConverter> conv24;
            if (FAILED(factory->CreateFormatConverter(conv24.GetAddressOf()))) return false;
            if (FAILED(conv24->Initialize(
                    frame.Get(), GUID_WICPixelFormat24bppBGR, WICBitmapDitherTypeNone,
                    nullptr, 0.0, WICBitmapPaletteTypeCustom))) {
                return false;
            }
            src24 = conv24;
        }

        std::vector<uint8_t> topDown(dstPixelBytes, 0);
        if (FAILED(src24->CopyPixels(
                nullptr, static_cast<UINT>(dstStride), static_cast<UINT>(dstPixelBytes), topDown.data()))) {
            return false;
        }

        outDib.resize(sizeof(BITMAPINFOHEADER) + dstPixelBytes);
        std::memcpy(outDib.data(), &bih, sizeof(BITMAPINFOHEADER));
        uint8_t* dstBase = outDib.data() + sizeof(BITMAPINFOHEADER);
        for (UINT y = 0; y < h; ++y) {
            const uint8_t* srcRow = topDown.data() + static_cast<size_t>(h - 1 - y) * dstStride;
            uint8_t* dstRow = dstBase + static_cast<size_t>(y) * dstStride;
            std::memcpy(dstRow, srcRow, dstStride);
        }
        return true;
    }

    ComPtr<IWICFormatConverter> conv;
    if (FAILED(factory->CreateFormatConverter(conv.GetAddressOf()))) return false;
    if (FAILED(conv->Initialize(
            frame.Get(), GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone,
            nullptr, 0.0, WICBitmapPaletteTypeCustom))) {
        return false;
    }

    const size_t srcStride = static_cast<size_t>(w) * 4u;
    const size_t srcBytes = srcStride * static_cast<size_t>(h);
    std::vector<uint8_t> topDown(srcBytes);
    if (FAILED(conv->CopyPixels(nullptr, static_cast<UINT>(srcStride), static_cast<UINT>(srcBytes), topDown.data()))) {
        return false;
    }

    outDib.resize(sizeof(BITMAPINFOHEADER) + dstPixelBytes);
    std::memcpy(outDib.data(), &bih, sizeof(BITMAPINFOHEADER));
    uint8_t* dstBase = outDib.data() + sizeof(BITMAPINFOHEADER);
    const size_t padBytes = dstStride - dstRowBytes;
    for (UINT y = 0; y < h; ++y) {
        const uint8_t* s = topDown.data() + static_cast<size_t>(h - 1 - y) * srcStride;
        uint8_t* d = dstBase + static_cast<size_t>(y) * dstStride;
        for (UINT x = 0; x < w; ++x, s += 4, d += 3) {
            const uint8_t a = s[3];
            if (a == 255) {
                d[0] = s[0];
                d[1] = s[1];
                d[2] = s[2];
            } else if (a == 0) {
                d[0] = 255;
                d[1] = 255;
                d[2] = 255;
            } else {
                const uint32_t inv = 255u - static_cast<uint32_t>(a);
                d[0] = static_cast<uint8_t>((static_cast<uint32_t>(s[0]) * a + 255u * inv + 127u) / 255u);
                d[1] = static_cast<uint8_t>((static_cast<uint32_t>(s[1]) * a + 255u * inv + 127u) / 255u);
                d[2] = static_cast<uint8_t>((static_cast<uint32_t>(s[2]) * a + 255u * inv + 127u) / 255u);
            }
        }
        if (padBytes > 0) {
            std::memset(d, 0, padBytes);
        }
    }
    return true;
}

bool decodePngFileToDibBytes(
    const std::filesystem::path& pngPath,
    std::vector<uint8_t>& outDib,
    std::vector<uint8_t>& outRawPng) {
    outDib.clear();
    outRawPng.clear();
    if (!readFileBytesFast(pngPath, outRawPng)) {
        return false;
    }
    return decodePngBytesTo24bppDibImpl(outRawPng, outDib);
}

}  // namespace

// ─────────────────────────────────────────────────────────────────────────────
// ClipboardManager 实现
// ─────────────────────────────────────────────────────────────────────────────

ClipboardManager& ClipboardManager::instance() {
    static ClipboardManager inst;
    return inst;
}

ClipboardManager::~ClipboardManager() {
    shutdown();
}

bool ClipboardManager::isExcludedProcessName(std::string_view processExeName, std::string_view excludedAppsCsv) {
    const std::string procLow = toLowerAscii(trimAscii(processExeName));
    if (procLow.empty()) return false;

    size_t pos = 0;
    while (pos <= excludedAppsCsv.size()) {
        const size_t sep = excludedAppsCsv.find_first_of(",;\n\r", pos);
        const std::string_view token = (sep == std::string_view::npos)
            ? excludedAppsCsv.substr(pos)
            : excludedAppsCsv.substr(pos, sep - pos);
        const std::string pat = toLowerAscii(trimAscii(token));
        if (!pat.empty()) {
            if (procLow == pat) return true;
            // 支持不写 .exe 后缀（如 "Bitwarden" 匹配 "bitwarden.exe"）
            if (pat.find('.') == std::string::npos && procLow == (pat + ".exe")) return true;
        }
        if (sep == std::string_view::npos) break;
        pos = sep + 1;
    }
    return false;
}

std::string ClipboardManager::fnv1a128Hex(const uint8_t* data, size_t len) {
    // 使用双 64 位独立盐值 FNV-1a 生成 128-bit 高抗碰撞指纹（无依赖、极速且跨 x64/ARM64 一致）
    uint64_t h1 = 0xcbf29ce484222325ULL;
    uint64_t h2 = 0x84222325cbf29ce4ULL ^ static_cast<uint64_t>(len);
    for (size_t i = 0; i < len; ++i) {
        const uint64_t b = data[i];
        h1 ^= b;
        h1 *= 0x100000001b3ULL;
        h2 ^= (b + static_cast<uint64_t>(i & 0xFFu));
        h2 *= 0x100000001b3ULL;
    }
    char buf[33]{};
    std::snprintf(buf, sizeof(buf), "%016llx%016llx",
                  static_cast<unsigned long long>(h1),
                  static_cast<unsigned long long>(h2));
    return std::string(buf);
}

std::string ClipboardManager::normalizeProcessKey(std::string_view processExeName) {
    return toLowerAscii(trimAscii(processExeName));
}

std::string ClipboardManager::normalizeFriendlyAppName(
    std::string_view fileDescription,
    std::string_view productName,
    std::string_view processExeName) {
    const std::string fallback = stripExeExtension(processExeName);
    const std::string cleanDesc = cleanVersionAppName(fileDescription, processExeName);
    const std::string cleanProd = cleanVersionAppName(productName, processExeName);
    const bool prodIsOsShell = !cleanProd.empty() && isGenericWindowsOsProductName(toLowerAscii(cleanProd));

    // 若 ProductName 简洁且非 "Microsoft Windows Operating System" 泛化壳名，
    // 而 FileDescription 为空或明显是冗长副标题（如 "Tools3000 Desktop Productivity Toolkit"），优先取 ProductName
    if (!cleanProd.empty() && !prodIsOsShell) {
        if (cleanDesc.empty()) {
            return cleanProd;
        }
        if (cleanDesc.size() > cleanProd.size() + 8 && cleanProd.size() <= 32) {
            return cleanProd;
        }
    }
    if (!cleanDesc.empty()) {
        return cleanDesc;
    }
    if (!cleanProd.empty() && !prodIsOsShell) {
        return cleanProd;
    }
    return fallback.empty() ? trimAscii(processExeName) : fallback;
}

void ClipboardManager::loadAppMetadataCacheLocked() {
    m_appMetaCache.clear();
    m_unresolvedAppKeys.clear();
    const std::filesystem::path dataDir = getDataDir();
    if (dataDir.empty()) return;

    const std::filesystem::path metaFile = dataDir / L"app_meta.json";
    std::error_code ec;
    if (!std::filesystem::exists(metaFile, ec)) return;

    try {
        std::ifstream ifs(metaFile, std::ios::binary);
        if (!ifs) return;
        const auto parsed = nlohmann::json::parse(ifs);
        if (!parsed.is_object()) return;

        for (auto it = parsed.begin(); it != parsed.end(); ++it) {
            if (m_appMetaCache.size() >= kMaxCachedSourceApps) break;
            if (!it.value().is_object()) continue;
            const std::string key = normalizeProcessKey(it.key());
            if (key.empty()) continue;

            SourceAppMetadata meta{};
            meta.displayName = it.value().value("name", "");
            meta.iconDataUrl = it.value().value("icon", "");
            meta.exePath = it.value().value("exePath", "");
            if (!meta.displayName.empty() || !meta.iconDataUrl.empty()) {
                m_appMetaCache[key] = std::move(meta);
            }
        }
    } catch (...) {
        // 忽略损坏缓存文件，后续采集与查询时自动重建
    }
}

void ClipboardManager::persistAppMetadataCacheLocked() const {
    const std::filesystem::path dataDir = getDataDir();
    if (dataDir.empty()) return;

    nlohmann::json root = nlohmann::json::object();
    for (const auto& [key, meta] : m_appMetaCache) {
        root[key] = {
            {"name", meta.displayName},
            {"icon", meta.iconDataUrl},
            {"exePath", meta.exePath},
        };
    }

    const std::filesystem::path metaFile = dataDir / L"app_meta.json";
    const std::filesystem::path tmpFile = dataDir / L"app_meta.json.tmp";
    std::error_code ec;
    std::filesystem::create_directories(dataDir, ec);
    {
        std::ofstream ofs(tmpFile, std::ios::binary | std::ios::trunc);
        if (!ofs) return;
        const std::string serialized = root.dump();
        ofs.write(serialized.data(), static_cast<std::streamsize>(serialized.size()));
    }
    std::filesystem::rename(tmpFile, metaFile, ec);
    if (ec) {
        std::filesystem::remove(metaFile, ec);
        ec.clear();
        std::filesystem::rename(tmpFile, metaFile, ec);
        if (ec) {
            std::filesystem::remove(tmpFile, ec);
        }
    }
}

bool ClipboardManager::recordSourceAppMetadataForPath(
    const std::string& processExeName,
    const std::wstring& exePath) {
    const std::string key = normalizeProcessKey(processExeName);
    if (key.empty() || exePath.empty()) return false;

    const std::string exePathUtf8 = tools3000::core::WinUtils::wstringToUtf8(exePath);
    {
        std::lock_guard<std::mutex> lock(m_appMetaMutex);
        const auto it = m_appMetaCache.find(key);
        if (it != m_appMetaCache.end() &&
            !it->second.iconDataUrl.empty() &&
            !it->second.displayName.empty() &&
            toLowerAscii(it->second.exePath) == toLowerAscii(exePathUtf8)) {
            return true;
        }
    }

    SourceAppMetadata extracted = extractSourceAppMetadataFromPath(processExeName, exePath);
    if (extracted.displayName.empty() && extracted.iconDataUrl.empty()) {
        return false;
    }

    std::lock_guard<std::mutex> lock(m_appMetaMutex);
    m_unresolvedAppKeys.erase(key);
    if (m_appMetaCache.size() >= kMaxCachedSourceApps &&
        m_appMetaCache.find(key) == m_appMetaCache.end()) {
        m_appMetaCache.erase(m_appMetaCache.begin());
    }
    m_appMetaCache[key] = std::move(extracted);
    persistAppMetadataCacheLocked();
    return true;
}

nlohmann::json ClipboardManager::buildAppMetadataForItems(const nlohmann::json& items) const {
    nlohmann::json out = nlohmann::json::object();
    if (!items.is_array() || items.empty()) return out;

    std::vector<std::string> uniqueKeys;
    std::unordered_map<std::string, std::string> rawExeByKey;
    for (const auto& item : items) {
        if (!item.is_object()) continue;
        const std::string rawApp = item.value("sourceApp", "");
        const std::string key = normalizeProcessKey(rawApp);
        if (key.empty()) continue;
        if (rawExeByKey.emplace(key, rawApp).second) {
            uniqueKeys.push_back(key);
        }
    }
    if (uniqueKeys.empty()) return out;

    std::vector<std::string> missingKeys;
    {
        std::lock_guard<std::mutex> lock(m_appMetaMutex);
        for (const auto& key : uniqueKeys) {
            const auto it = m_appMetaCache.find(key);
            if (it != m_appMetaCache.end() && (!it->second.iconDataUrl.empty() || !it->second.displayName.empty())) {
                out[key] = {
                    {"name", it->second.displayName},
                    {"icon", it->second.iconDataUrl},
                };
            } else if (m_unresolvedAppKeys.find(key) == m_unresolvedAppKeys.end()) {
                missingKeys.push_back(key);
            }
        }
    }

    // 针对升级前遗留的历史条目（尚未在 app_meta.json 登记），单次快照批量补齐真实图标与友好名
    if (!missingKeys.empty()) {
        const auto resolvedPaths = resolveProcessPathsBatch(missingKeys);
        std::vector<std::pair<std::string, SourceAppMetadata>> newlyExtracted;
        newlyExtracted.reserve(resolvedPaths.size());
        for (const auto& [key, path] : resolvedPaths) {
            const auto rawIt = rawExeByKey.find(key);
            const std::string rawExe = (rawIt != rawExeByKey.end()) ? rawIt->second : key;
            SourceAppMetadata meta = extractSourceAppMetadataFromPath(rawExe, path);
            if (!meta.displayName.empty() || !meta.iconDataUrl.empty()) {
                newlyExtracted.emplace_back(key, std::move(meta));
            }
        }

        std::lock_guard<std::mutex> lock(m_appMetaMutex);
        bool dirty = false;
        for (auto& [key, meta] : newlyExtracted) {
            m_unresolvedAppKeys.erase(key);
            out[key] = {
                {"name", meta.displayName},
                {"icon", meta.iconDataUrl},
            };
            if (m_appMetaCache.size() >= kMaxCachedSourceApps &&
                m_appMetaCache.find(key) == m_appMetaCache.end()) {
                m_appMetaCache.erase(m_appMetaCache.begin());
            }
            m_appMetaCache[key] = std::move(meta);
            dirty = true;
        }
        for (const auto& key : missingKeys) {
            if (m_appMetaCache.find(key) == m_appMetaCache.end()) {
                m_unresolvedAppKeys.insert(key);
            }
        }
        if (dirty) {
            persistAppMetadataCacheLocked();
        }
    }

    return out;
}

bool ClipboardManager::loadStoreOnCurrentThread(bool useBackgroundIo) {
    if (m_storeReady.load(std::memory_order_acquire)) {
        return m_storeInitOk.load(std::memory_order_acquire);
    }

    std::filesystem::path dataDir;
    std::filesystem::path blobsDir;
    {
        std::lock_guard<std::mutex> lock(m_settingsMutex);
        dataDir = m_dataDir;
        blobsDir = m_blobsDir;
    }

    bool ok = false;
    {
        tools3000::core::ScopedBackgroundIoPriority bgIo(useBackgroundIo);
        std::error_code ec;
        std::filesystem::create_directories(blobsDir, ec);
        // 顺序预读 history.t3k 与 app_meta.json 进 OS 页缓存，显著压缩机械硬盘冷启动随机寻道耗时
        (void)tools3000::core::WinUtils::prefetchFileToOsCache(dataDir / L"history.t3k");
        (void)tools3000::core::WinUtils::prefetchFileToOsCache(dataDir / L"app_meta.json", 4ULL * 1024ULL * 1024ULL);

        const std::string dataDirUtf8 = tools3000::core::WinUtils::wstringToUtf8(dataDir.wstring());
        applyTrashPolicyFromSettings(getSettings().trashRetentionDays); t3k_clip_set_dedup_enabled(getSettings().dedupEnabled ? 1 : 0);
        ok = (t3k_clip_init(dataDirUtf8.c_str()) != 0);
        if (!ok) {
            LOG_ERROR("ClipboardManager: Rust persistent store init failed for {}", dataDirUtf8);
        } else {
            applyTrashPolicyFromSettings(getSettings().trashRetentionDays); t3k_clip_set_dedup_enabled(getSettings().dedupEnabled ? 1 : 0);
            std::lock_guard<std::mutex> lock(m_appMetaMutex);
            loadAppMetadataCacheLocked();
        }
    }

    {
        std::lock_guard<std::mutex> lock(m_storeReadyMutex);
        m_storeInitOk.store(ok, std::memory_order_release);
        m_storeReady.store(true, std::memory_order_release);
    }
    m_storeReadyCv.notify_all();
    return ok;
}

void ClipboardManager::triggerDeferredStoreLoad() const {
    if (m_storeReady.load(std::memory_order_acquire)) return;
    if (!m_initialized.load(std::memory_order_acquire)) return;
    if (!m_storeLoadRequested.exchange(true, std::memory_order_acq_rel)) {
        std::lock_guard<std::mutex> lock(m_queueMutex);
        m_queueCv.notify_one();
    }
}

bool ClipboardManager::waitForStoreReady(uint32_t timeoutMs) const {
    if (m_storeReady.load(std::memory_order_acquire)) {
        return m_storeInitOk.load(std::memory_order_acquire);
    }
    if (!m_initialized.load(std::memory_order_acquire)) {
        return false;
    }
    triggerDeferredStoreLoad();
    std::unique_lock<std::mutex> lock(m_storeReadyMutex);
    m_storeReadyCv.wait_for(
        lock,
        std::chrono::milliseconds(timeoutMs),
        [this]() { return m_storeReady.load(std::memory_order_acquire) || !m_initialized.load(std::memory_order_acquire); });
    return m_storeReady.load(std::memory_order_acquire) && m_storeInitOk.load(std::memory_order_acquire);
}

bool ClipboardManager::initialize(
    HINSTANCE hInstance,
    const std::filesystem::path& customDataDir,
    bool deferDiskLoad) {
    if (m_initialized.load(std::memory_order_acquire)) {
        return true;
    }

    m_storeReady.store(false, std::memory_order_release);
    m_storeInitOk.store(false, std::memory_order_release);
    m_storeLoadRequested.store(false, std::memory_order_release);

    // 1. 加载单一事实源配置
    const ClipboardSettings loaded = loadSettings();

    {
        std::lock_guard<std::mutex> lock(m_settingsMutex);
        m_settings = loaded;
        m_dataDir = customDataDir.empty() ? resolveDefaultClipboardDataDir() : customDataDir;
        m_blobsDir = m_dataDir / L"blobs";
    }
    m_pasteQueueHijackCtrlVFast.store(loaded.pasteQueueHijackCtrlV, std::memory_order_release);
    t3k_clip_set_dedup_enabled(loaded.dedupEnabled ? 1 : 0); applyTrashPolicyFromSettings(loaded.trashRetentionDays);
    m_pasteQueue.setStateObserver([this](const PasteQueueSnapshot& snap) {
        handlePasteQueueSnapshotChanged(snap);
    });

    // 2. 启动 Rust 持久化存储内核：
    //    - 同步模式（单元测试/显式直启）：当场加载完毕确保零竞态确定性；
    //    - 延迟模式（主进程启动）：主线程 0 磁盘读盘；若剪贴板未启用则完全 0 触盘；若已启用则由后台工作线程以低 I/O 优先级顺序预读加载。
    const std::string dataDirUtf8 = tools3000::core::WinUtils::wstringToUtf8(m_dataDir.wstring());
    if (!deferDiskLoad) {
        m_storeLoadRequested.store(true, std::memory_order_release);
        if (!loadStoreOnCurrentThread(false)) {
            return false;
        }
    } else if (loaded.enabled) {
        m_storeLoadRequested.store(true, std::memory_order_release);
    }

    // 3. 注册 Windows 标准隐私、图片、富文本 (HTML/RTF) 与电子表格特征剪贴板格式
    m_fmtExcludeMonitor = RegisterClipboardFormatW(L"ExcludeClipboardContentFromMonitorProcessing");
    m_fmtCanIncludeHistory = RegisterClipboardFormatW(L"CanIncludeInClipboardHistory");
    m_fmtViewerIgnore = RegisterClipboardFormatW(L"Clipboard Viewer Ignore");
    m_fmtTextExpanderNonce = RegisterClipboardFormatW(L"Tools3000_TextExpander_Nonce");
    m_fmtPinMeta = RegisterClipboardFormatW(L"Tools3000_PinMetadata");
    m_fmtPng = RegisterClipboardFormatW(L"PNG");
    m_fmtHtml = RegisterClipboardFormatW(L"HTML Format");
    m_fmtRtf = RegisterClipboardFormatW(L"Rich Text Format");
    m_fmtXmlSpreadsheet = RegisterClipboardFormatW(L"XML Spreadsheet");
    m_fmtBiff12 = RegisterClipboardFormatW(L"Biff12");
    m_fmtBiff8 = RegisterClipboardFormatW(L"Biff8");
    m_fmtBiff5 = RegisterClipboardFormatW(L"Biff5");
    m_fmtCsv = RegisterClipboardFormatW(L"Csv");
    m_lastProcessedSeq = GetClipboardSequenceNumber();
    m_lastBypassedSeq.store(0, std::memory_order_release);

    // 3.5 订阅进程内截图直通旁路事件：复用已编码 PNG 直接入库并记录序列号，
    //     避免后续 WM_CLIPBOARDUPDATE 二次 OpenClipboard 与微信/浏览器 Ctrl+V 发生锁争抢。
    m_internalImageSubId = tools3000::core::EventBus::instance()
        .subscribe<tools3000::core::InternalClipboardImageCopiedEvent>(
            [this](const tools3000::core::InternalClipboardImageCopiedEvent& ev) {
                if (!m_initialized.load(std::memory_order_acquire) ||
                    !m_enabled.load(std::memory_order_acquire)) {
                    return;
                }
                if (m_internalBypassDepth.load(std::memory_order_acquire) > 0) {
                    return;
                }
                if (ev.sequenceNumber == 0) {
                    return;
                }
                // 无论用户是否启用图片历史记录、是否超体积或命中排除名单，先无条件登记进程内旁路序列号，
                // 彻底避免 45ms 后本进程 WM_CLIPBOARDUPDATE 回头调用 OpenClipboard 与用户 Ctrl+V 发生锁争抢！
                m_lastBypassedSeq.store(static_cast<DWORD>(ev.sequenceNumber), std::memory_order_release);
                if (ev.pngBytes.size() <= 24) {
                    return;
                }
                const ClipboardSettings snap = getSettings();
                if (!snap.captureImages) {
                    return;
                }
                const size_t maxImgBytes = static_cast<size_t>(snap.maxImageMb) * 1024u * 1024u;
                if (ev.pngBytes.size() > maxImgBytes) {
                    return;
                }
                if (isExcludedProcessName(ev.sourceApp, snap.excludedApps)) {
                    return;
                }
                PendingCaptureTask task{};
                task.kind = 1; // Image
                task.rawPngBytes = ev.pngBytes;
                task.sourceApp = ev.sourceApp.empty() ? "Tools3000.exe" : ev.sourceApp;
                task.sourceGroupKey = ev.replaceBaseGroupKey;
                task.replaceSameGroup = !ev.replaceBaseGroupKey.empty() && ev.replaceSameGroup;
                enqueueTask(std::move(task));
            });

    // 4. 创建后台图片编码与入库单工作线程
    m_worker = std::jthread([this](std::stop_token st) { workerLoop(st); });

    // 5. 创建 0% CPU 事件驱动 HWND_MESSAGE 窗口并按配置注册监听
    if (hInstance != nullptr) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        wc.lpfnWndProc = &ClipboardManager::listenerWndProc;
        wc.hInstance = hInstance;
        wc.lpszClassName = kListenerWndClass;
        RegisterClassExW(&wc);

        m_listenerHwnd = CreateWindowExW(
            0, kListenerWndClass, L"", 0, 0, 0, 0, 0,
            HWND_MESSAGE, nullptr, hInstance, this);
    }

    m_enabled.store(loaded.enabled, std::memory_order_release);
    m_initialized.store(true, std::memory_order_release);
    ensureListenerRegistered(loaded.enabled);
    registerNoteSyncListener();

    // 6. 遵循依赖倒置原则 (DIP) 向 ConfigBackupService 注册剪贴板快照提供者（shutdown 时严格注销）
    tools3000::core::backup::ClipboardBackupProvider backupProvider{};
    backupProvider.exportSnapshot =
        [this](const tools3000::core::backup::BackupScope& scope,
               nlohmann::json& outPayload,
               std::string& outError) -> bool {
            return exportClipboardBackupJson(scope, outPayload, outError);
        };
    backupProvider.importSnapshot =
        [this](const tools3000::core::backup::BackupScope& scope,
               const nlohmann::json& payload,
               int& outImportedCount,
               std::string& outError) -> bool {
            return importClipboardBackupJson(scope, payload, outImportedCount, outError);
        };
    tools3000::core::backup::ConfigBackupService::instance().setClipboardBackupProvider(
        std::move(backupProvider));

    LOG_INFO("ClipboardManager: initialized (enabled={}, dataDir={})", loaded.enabled, dataDirUtf8);
    return true;
}

void ClipboardManager::shutdown() {
    if (!m_initialized.exchange(false, std::memory_order_acq_rel)) {
        return;
    }
    // 首要注销备份回调，彻底杜绝停机/析构后悬空 this 指针
    tools3000::core::backup::ConfigBackupService::instance().setClipboardBackupProvider({});
    m_enabled.store(false, std::memory_order_release);
    if (m_internalImageSubId != 0) {
        tools3000::core::EventBus::instance().unsubscribe(m_internalImageSubId);
        m_internalImageSubId = 0;
    }
    m_lastBypassedSeq.store(0, std::memory_order_release);
    m_pasteQueueHijackCtrlVFast.store(false, std::memory_order_release);
    m_autoFillGeneration.fetch_add(1, std::memory_order_acq_rel);
    m_pasteQueue.setStateObserver(nullptr);
    m_pasteQueue.clear();
    ensureListenerRegistered(false);

    if (m_listenerHwnd) {
        KillTimer(m_listenerHwnd, IDT_CLIP_DEBOUNCE);
        DestroyWindow(m_listenerHwnd);
        m_listenerHwnd = nullptr;
    }

    if (m_queueDeliveryWorker.joinable()) {
        m_queueDeliveryWorker.request_stop();
        m_queueDeliveryCv.notify_all();
        m_queueDeliveryWorker.join();
    }
    {
        std::lock_guard<std::mutex> dlock(m_queueDeliveryMutex);
        m_queueDeliveryTasks.clear();
    }

    if (m_worker.joinable()) {
        m_worker.request_stop();
        m_queueCv.notify_all();
        m_worker.join();
    }
    {
        std::lock_guard<std::mutex> qlock(m_queueMutex);
        m_queue.clear();
    }
    {
        std::lock_guard<std::mutex> mlock(m_appMetaMutex);
        m_appMetaCache.clear();
        m_unresolvedAppKeys.clear();
    }

    if (m_storeInitOk.load(std::memory_order_acquire)) {
        t3k_clip_shutdown();
    }
    {
        std::lock_guard<std::mutex> lock(m_storeReadyMutex);
        m_storeLoadRequested.store(false, std::memory_order_release);
        m_storeReady.store(false, std::memory_order_release);
        m_storeInitOk.store(false, std::memory_order_release);
    }
    m_storeReadyCv.notify_all();
    LOG_INFO("ClipboardManager: shutdown complete");
}

void ClipboardManager::ensureListenerRegistered(bool shouldListen) {
    if (!m_listenerHwnd || !IsWindow(m_listenerHwnd)) return;
    if (shouldListen && !m_listenerRegistered) {
        if (AddClipboardFormatListener(m_listenerHwnd)) {
            m_listenerRegistered = true;
            m_lastProcessedSeq = GetClipboardSequenceNumber();
        }
    } else if (!shouldListen && m_listenerRegistered) {
        KillTimer(m_listenerHwnd, IDT_CLIP_DEBOUNCE);
        RemoveClipboardFormatListener(m_listenerHwnd);
        m_listenerRegistered = false;
    }
}

void ClipboardManager::notifyPopupVisibilityHint(bool visible, uint64_t showEpoch) noexcept {
    m_popupVisibleHint.store(visible, std::memory_order_release);
    if (showEpoch > 0) {
        uint64_t cur = m_popupShowEpochHint.load(std::memory_order_acquire);
        while (showEpoch > cur &&
               !m_popupShowEpochHint.compare_exchange_weak(cur, showEpoch, std::memory_order_acq_rel)) {
        }
    }
}

ClipboardSettings ClipboardManager::loadSettings() const {
    auto& cfg = tools3000::core::ConfigManager::instance();
    ClipboardSettings loaded{};
    loaded.enabled = cfg.has("/plugins/clipboard/enabled") ? cfg.get<bool>("/plugins/clipboard/enabled", true) : cfg.get<bool>("/clipboard/enabled", true);
    loaded.hotkey = cfg.get<std::string>("/hotkeys/Toggle Clipboard", "Alt+V");
    loaded.maxItems = std::clamp(cfg.get<int>("/clipboard/maxItems", kDefaultClipboardMaxItems), kMinClipboardMaxItems, kMaxClipboardMaxItems);
    loaded.maxDays = std::clamp(cfg.get<int>("/clipboard/maxDays", 30), 0, 3650); syncTrashSettingsOnLoad(loaded);
    loaded.maxImageMb = std::clamp(cfg.get<int>("/clipboard/maxImageMb", 16), 1, 64);
    loaded.autoPaste = cfg.get<bool>("/clipboard/autoPaste", true);
    loaded.plainTextByDefault = cfg.get<bool>("/clipboard/plainTextByDefault", false);
    loaded.captureImages = cfg.get<bool>("/clipboard/captureImages", true);
    loaded.captureFiles = cfg.get<bool>("/clipboard/captureFiles", true);
    loaded.dedupEnabled = cfg.get<bool>("/clipboard/dedupEnabled", true);
    loaded.promoteOnPaste = cfg.get<bool>("/clipboard/promoteOnPaste", false);
    loaded.hidePinnedInOtherCategories = cfg.get<bool>("/clipboard/hidePinnedInOtherCategories", false);
    loaded.hideOnBlur = cfg.get<bool>("/clipboard/hideOnBlur", true);
    loaded.hideOnPaste = cfg.get<bool>("/clipboard/hideOnPaste", true);
    loaded.hideOnPin = cfg.get<bool>("/clipboard/hideOnPin", true);
    loaded.keepOpenAfterDrag = cfg.get<bool>("/clipboard/keepOpenAfterDrag", true);
    loaded.singleClickPaste = cfg.get<bool>("/clipboard/singleClickPaste", false);
    loaded.autoFocusSearchOnShow = cfg.get<bool>("/clipboard/autoFocusSearchOnShow", false);
    loaded.listDensity = normalizeListDensity(cfg.get<std::string>("/clipboard/listDensity", "comfortable"));
    loaded.rememberDensityPerCategory = cfg.get<bool>("/clipboard/rememberDensityPerCategory", false);
    loaded.densityScopeHintDismissed = cfg.get<bool>("/clipboard/densityScopeHintDismissed", false) || loaded.rememberDensityPerCategory;
    loaded.listDensityByCategory = parseListDensityByCategoryJson(cfg.get<nlohmann::json>("/clipboard/listDensityByCategory", nlohmann::json::object()));
    loaded.showPreviewPane = cfg.get<bool>("/clipboard/showPreviewPane", true);
    loaded.minimalMode = cfg.get<bool>("/clipboard/minimalMode", false);
    loaded.hoverPreviewMode = normalizeHoverPreviewMode(cfg.get<std::string>("/clipboard/hoverPreviewMode", "single_only"));
    loaded.windowPositionMode = normalizeWindowPositionMode(cfg.get<std::string>("/clipboard/windowPositionMode", "follow_mouse"));
    loaded.windowWidthDip = std::clamp(cfg.get<int>("/clipboard/windowWidthDip", 760), 380, 2400);
    loaded.singlePaneWidthDip = std::clamp(cfg.get<int>("/clipboard/singlePaneWidthDip", 420), 380, 1200);
    loaded.splitPaneWidthDip = std::clamp(cfg.has("/clipboard/splitPaneWidthDip") ? cfg.get<int>("/clipboard/splitPaneWidthDip", 760) : loaded.windowWidthDip, 560, 2400);
    loaded.windowHeightDip = std::clamp(cfg.get<int>("/clipboard/windowHeightDip", 560), 360, 1600);
    loaded.hasFixedAnchor = cfg.get<bool>("/clipboard/hasFixedAnchor", false);
    loaded.fixedX = cfg.get<int>("/clipboard/fixedX", 0);
    loaded.fixedY = cfg.get<int>("/clipboard/fixedY", 0);
    loaded.fixedRelX = std::clamp(cfg.get<double>("/clipboard/fixedRelX", 0.5), 0.0, 1.0);
    loaded.fixedRelY = std::clamp(cfg.get<double>("/clipboard/fixedRelY", 0.38), 0.0, 1.0);
    loaded.fixedMonitorDevice = cfg.get<std::string>("/clipboard/fixedMonitorDevice", "");
    loaded.hasLastAnchor = cfg.get<bool>("/clipboard/hasLastAnchor", false);
    loaded.lastX = cfg.get<int>("/clipboard/lastX", 0);
    loaded.lastY = cfg.get<int>("/clipboard/lastY", 0);
    loaded.lastRelX = std::clamp(cfg.get<double>("/clipboard/lastRelX", 0.5), 0.0, 1.0);
    loaded.lastRelY = std::clamp(cfg.get<double>("/clipboard/lastRelY", 0.38), 0.0, 1.0);
    loaded.lastMonitorDevice = cfg.get<std::string>("/clipboard/lastMonitorDevice", "");
    if (!loaded.hasLastAnchor && loaded.hasFixedAnchor && loaded.windowPositionMode == "remember_last") {
        loaded.hasLastAnchor = true; loaded.lastX = loaded.fixedX; loaded.lastY = loaded.fixedY;
        loaded.lastRelX = loaded.fixedRelX; loaded.lastRelY = loaded.fixedRelY; loaded.lastMonitorDevice = loaded.fixedMonitorDevice;
    }
    loaded.lockWindowBounds = cfg.get<bool>("/clipboard/lockWindowBounds", false);
    loaded.excludedApps = cfg.get<std::string>("/clipboard/excludedApps", loaded.excludedApps);
    loaded.pasteQueuePasteHotkey = cfg.get<std::string>("/hotkeys/Paste Queue Next", "Alt+Q");
    loaded.pasteQueueRecordHotkey = cfg.get<std::string>("/hotkeys/Toggle Paste Queue Recording", "Alt+Shift+Q");
    loaded.pasteQueueAutoFillHotkey = cfg.get<std::string>("/hotkeys/Paste Queue Auto-Fill Tab", "");
    loaded.pasteQueueHijackCtrlV = cfg.get<bool>("/clipboard/pasteQueueHijackCtrlV", false);
    loaded.pasteQueueShowOverlay = cfg.get<bool>("/clipboard/pasteQueueShowOverlay", true);
    loaded.pasteQueueTabDelayMs = std::clamp(cfg.get<int>("/clipboard/pasteQueueTabDelayMs", 65), 25, 500);
    return loaded;
}

ClipboardSettings ClipboardManager::getSettings() const {
    std::lock_guard<std::mutex> lock(m_settingsMutex);
    return m_settings;
}

nlohmann::json ClipboardManager::getSettingsJson() const { return settingsToJson(getSettings()); }

bool ClipboardManager::updateSettings(const ClipboardSettings& next) {
    ClipboardSettings clamped = next;
    clamped.maxItems = std::clamp(clamped.maxItems, kMinClipboardMaxItems, kMaxClipboardMaxItems);
    clamped.maxDays = std::clamp(clamped.maxDays, 0, 3650); clamped.trashRetentionDays = std::clamp(clamped.trashRetentionDays, 0, kMaxClipboardTrashRetentionDays);
    clamped.maxImageMb = std::clamp(clamped.maxImageMb, 1, 64);
    clamped.listDensity = normalizeListDensity(clamped.listDensity);
    if (clamped.rememberDensityPerCategory) clamped.densityScopeHintDismissed = true;
    clamped.listDensityByCategory = normalizeListDensityByCategory(clamped.listDensityByCategory);
    clamped.hoverPreviewMode = normalizeHoverPreviewMode(clamped.hoverPreviewMode);
    clamped.windowPositionMode = normalizeWindowPositionMode(clamped.windowPositionMode);
    clamped.windowWidthDip = std::clamp(clamped.windowWidthDip, 380, 2400);
    clamped.singlePaneWidthDip = std::clamp(clamped.singlePaneWidthDip, 380, 1200);
    clamped.splitPaneWidthDip = std::clamp(clamped.splitPaneWidthDip, 560, 2400);
    clamped.windowHeightDip = std::clamp(clamped.windowHeightDip, 360, 1600);
    clamped.fixedRelX = std::clamp(clamped.fixedRelX, 0.0, 1.0);
    clamped.fixedRelY = std::clamp(clamped.fixedRelY, 0.0, 1.0);
    clamped.lastRelX = std::clamp(clamped.lastRelX, 0.0, 1.0);
    clamped.lastRelY = std::clamp(clamped.lastRelY, 0.0, 1.0);
    clamped.pasteQueueTabDelayMs = std::clamp(clamped.pasteQueueTabDelayMs, 25, 500);
    const nlohmann::json densityByCategoryJson = listDensityByCategoryToJson(clamped.listDensityByCategory);

    {
        std::lock_guard<std::mutex> lock(m_settingsMutex);
        // #553：调用方修改 windowWidthDip 但未显式修改单/双栏宽度时，同步对齐当前有效栏位，避免旧栏位宽度吞掉新设置
        const bool widthChanged = (clamped.windowWidthDip != m_settings.windowWidthDip);
        const bool singleChanged = (clamped.singlePaneWidthDip != m_settings.singlePaneWidthDip);
        const bool splitChanged = (clamped.splitPaneWidthDip != m_settings.splitPaneWidthDip);
        if (widthChanged && !singleChanged && !splitChanged) {
            if (!clamped.showPreviewPane || clamped.minimalMode) {
                clamped.singlePaneWidthDip = std::clamp(clamped.windowWidthDip, 380, 1200);
            } else {
                clamped.splitPaneWidthDip = std::clamp(clamped.windowWidthDip, 560, 2400);
            }
        }
        m_settings = clamped;
    }
    m_enabled.store(clamped.enabled, std::memory_order_release);
    m_pasteQueueHijackCtrlVFast.store(clamped.pasteQueueHijackCtrlV, std::memory_order_release);

    auto& cfg = tools3000::core::ConfigManager::instance(); // Issue #416 审计：此处仅写固定标量键，动态映射 listDensityByCategory 下方以 cfg.set 整棵替换，杜绝 RFC 7396 mergePatch 无法清空旧键
    const bool saved = cfg.mergePatch({
        {"clipboard", {
            {"enabled", clamped.enabled}, {"maxItems", clamped.maxItems}, {"maxDays", clamped.maxDays},
            {"trashRetentionDays", clamped.trashRetentionDays}, {"maxImageMb", clamped.maxImageMb},
            {"autoPaste", clamped.autoPaste}, {"plainTextByDefault", clamped.plainTextByDefault},
            {"captureImages", clamped.captureImages}, {"captureFiles", clamped.captureFiles},
            {"dedupEnabled", clamped.dedupEnabled}, {"promoteOnPaste", clamped.promoteOnPaste},
            {"hidePinnedInOtherCategories", clamped.hidePinnedInOtherCategories},
            {"hideOnBlur", clamped.hideOnBlur}, {"hideOnPaste", clamped.hideOnPaste}, {"hideOnPin", clamped.hideOnPin},
            {"keepOpenAfterDrag", clamped.keepOpenAfterDrag}, {"singleClickPaste", clamped.singleClickPaste},
            {"autoFocusSearchOnShow", clamped.autoFocusSearchOnShow},
            {"listDensity", clamped.listDensity}, {"rememberDensityPerCategory", clamped.rememberDensityPerCategory},
            {"densityScopeHintDismissed", clamped.densityScopeHintDismissed},
            {"showPreviewPane", clamped.showPreviewPane}, {"minimalMode", clamped.minimalMode},
            {"hoverPreviewMode", clamped.hoverPreviewMode}, {"windowPositionMode", clamped.windowPositionMode},
            {"windowWidthDip", clamped.windowWidthDip}, {"singlePaneWidthDip", clamped.singlePaneWidthDip},
            {"splitPaneWidthDip", clamped.splitPaneWidthDip}, {"windowHeightDip", clamped.windowHeightDip},
            {"hasFixedAnchor", clamped.hasFixedAnchor}, {"fixedX", clamped.fixedX}, {"fixedY", clamped.fixedY},
            {"fixedRelX", clamped.fixedRelX}, {"fixedRelY", clamped.fixedRelY}, {"fixedMonitorDevice", clamped.fixedMonitorDevice},
            {"hasLastAnchor", clamped.hasLastAnchor}, {"lastX", clamped.lastX}, {"lastY", clamped.lastY},
            {"lastRelX", clamped.lastRelX}, {"lastRelY", clamped.lastRelY}, {"lastMonitorDevice", clamped.lastMonitorDevice},
            {"lockWindowBounds", clamped.lockWindowBounds}, {"excludedApps", clamped.excludedApps},
            {"pasteQueueHijackCtrlV", clamped.pasteQueueHijackCtrlV}, {"pasteQueueShowOverlay", clamped.pasteQueueShowOverlay},
            {"pasteQueueTabDelayMs", clamped.pasteQueueTabDelayMs}
        }},
        {"plugins", {
            {"clipboard", {{"enabled", clamped.enabled}}}
        }}
    }, "/clipboard");
    const bool densityMapSaved = cfg.set("/clipboard/listDensityByCategory", densityByCategoryJson);

    tools3000::core::MainThreadDispatcher::instance().post([this, en = clamped.enabled]() {
        ensureListenerRegistered(en);
    });

    t3k_clip_set_dedup_enabled(clamped.dedupEnabled ? 1 : 0); applyTrashPolicyFromSettings(clamped.trashRetentionDays);
    if (m_initialized.load(std::memory_order_acquire) && m_storeReady.load(std::memory_order_acquire) &&
        m_storeInitOk.load(std::memory_order_acquire)) {
        (void)t3k_clip_prune(static_cast<uint32_t>(clamped.maxItems), static_cast<uint32_t>(clamped.maxDays));
    }
    tools3000::core::MessageBridge::instance().pushEvent(
        "clipboard:settingsChanged",
        {
            {"autoPaste", clamped.autoPaste}, {"trashRetentionDays", clamped.trashRetentionDays},
            {"plainTextByDefault", clamped.plainTextByDefault},
            {"dedupEnabled", clamped.dedupEnabled},
            {"promoteOnPaste", clamped.promoteOnPaste},
            {"hidePinnedInOtherCategories", clamped.hidePinnedInOtherCategories},
            {"hideOnBlur", clamped.hideOnBlur},
            {"hideOnPaste", clamped.hideOnPaste},
            {"hideOnPin", clamped.hideOnPin},
            {"keepOpenAfterDrag", clamped.keepOpenAfterDrag},
            {"singleClickPaste", clamped.singleClickPaste},
            {"autoFocusSearchOnShow", clamped.autoFocusSearchOnShow},
            {"listDensity", clamped.listDensity}, {"rememberDensityPerCategory", clamped.rememberDensityPerCategory},
            {"densityScopeHintDismissed", clamped.densityScopeHintDismissed}, {"listDensityByCategory", densityByCategoryJson},
            {"showPreviewPane", clamped.showPreviewPane},
            {"minimalMode", clamped.minimalMode},
            {"hoverPreviewMode", clamped.hoverPreviewMode},
            {"windowPositionMode", clamped.windowPositionMode},
            {"windowWidthDip", clamped.windowWidthDip},
            {"singlePaneWidthDip", clamped.singlePaneWidthDip},
            {"splitPaneWidthDip", clamped.splitPaneWidthDip},
            {"windowHeightDip", clamped.windowHeightDip},
            {"hasFixedAnchor", clamped.hasFixedAnchor}, {"fixedX", clamped.fixedX}, {"fixedY", clamped.fixedY}, {"fixedMonitorDevice", clamped.fixedMonitorDevice},
            {"hasLastAnchor", clamped.hasLastAnchor}, {"lastX", clamped.lastX}, {"lastY", clamped.lastY}, {"lastMonitorDevice", clamped.lastMonitorDevice},
            {"lockWindowBounds", clamped.lockWindowBounds},
            {"pasteQueuePasteHotkey", clamped.pasteQueuePasteHotkey},
            {"pasteQueueRecordHotkey", clamped.pasteQueueRecordHotkey},
            {"pasteQueueAutoFillHotkey", clamped.pasteQueueAutoFillHotkey},
            {"pasteQueueHijackCtrlV", clamped.pasteQueueHijackCtrlV},
            {"pasteQueueShowOverlay", clamped.pasteQueueShowOverlay},
            {"pasteQueueTabDelayMs", clamped.pasteQueueTabDelayMs}
        });
    return saved && densityMapSaved;
}

void ClipboardManager::setEnabled(bool enabled) {
    auto s = getSettings();
    s.enabled = enabled;
    m_enabled.store(enabled, std::memory_order_release);
    {
        std::lock_guard<std::mutex> lock(m_settingsMutex);
        m_settings.enabled = enabled;
    }
    if (enabled) {
        triggerDeferredStoreLoad();
    }
    tools3000::core::MainThreadDispatcher::instance().post([this, enabled]() {
        ensureListenerRegistered(enabled);
    });
}

LRESULT CALLBACK ClipboardManager::listenerWndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    ClipboardManager* self = nullptr;
    if (msg == WM_NCCREATE) {
        const auto* cs = reinterpret_cast<const CREATESTRUCTW*>(lp);
        self = static_cast<ClipboardManager*>(cs->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    } else {
        self = reinterpret_cast<ClipboardManager*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    }

    if (self) {
        if (msg == WM_CLIPBOARDUPDATE) {
            if (self->m_enabled.load(std::memory_order_acquire)) {
                self->m_openRetryCount = 0;
                // 45ms 轻量防抖，合并 Office/浏览器单次复制产生的多段写入
                SetTimer(hwnd, IDT_CLIP_DEBOUNCE, kDebounceMs, nullptr);
            }
            return 0;
        }
        if (msg == WM_TIMER && wp == IDT_CLIP_DEBOUNCE) {
            KillTimer(hwnd, IDT_CLIP_DEBOUNCE);
            self->handleClipboardUpdateDebounced();
            return 0;
        }
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

void ClipboardManager::beginInternalClipboardBypass() noexcept {
    m_internalBypassDepth.fetch_add(1, std::memory_order_acq_rel);
}

void ClipboardManager::endInternalClipboardBypass(DWORD finalSeqToSuppress) noexcept {
    const DWORD seq = (finalSeqToSuppress != 0) ? finalSeqToSuppress : GetClipboardSequenceNumber();
    if (seq != 0) {
        m_suppressedSeq.store(seq, std::memory_order_release);
    }
    const int prev = m_internalBypassDepth.fetch_sub(1, std::memory_order_acq_rel);
    if (prev <= 0) {
        m_internalBypassDepth.store(0, std::memory_order_release);
    }
}

bool ClipboardManager::isSpreadsheetProcessName(std::string_view processExeName) noexcept {
    if (processExeName.empty()) return false;
    // 去掉可能的路径前缀，只比对最终可执行文件名（大小写无关）
    const size_t slashPos = processExeName.find_last_of("\\/");
    const std::string_view base = (slashPos == std::string_view::npos)
        ? processExeName
        : processExeName.substr(slashPos + 1);
    auto eqI = [](std::string_view a, std::string_view b) noexcept -> bool {
        if (a.size() != b.size()) return false;
        for (size_t i = 0; i < a.size(); ++i) {
            const unsigned char ca = static_cast<unsigned char>(a[i]);
            const unsigned char cb = static_cast<unsigned char>(b[i]);
            const char la = (ca >= 'A' && ca <= 'Z') ? static_cast<char>(ca - 'A' + 'a') : static_cast<char>(ca);
            const char lb = (cb >= 'A' && cb <= 'Z') ? static_cast<char>(cb - 'A' + 'a') : static_cast<char>(cb);
            if (la != lb) return false;
        }
        return true;
    };
    // 专用电子表格宿主进程：WPS 表格 (et.exe)、Microsoft Excel (excel.exe)、LibreOffice Calc (scalc.exe)
    // 注意：聚合多组件宿主 wps.exe 通过剪贴板格式指纹区分 WPS 表格 vs WPS 文字，绝不误伤 WPS 文字富文本。
    return eqI(base, "et.exe") || eqI(base, "excel.exe") || eqI(base, "scalc.exe");
}

bool ClipboardManager::isSpreadsheetFormatName(std::wstring_view formatName) noexcept {
    if (formatName.empty()) return false;
    auto containsIgnoreCase = [&](std::wstring_view needle) noexcept -> bool {
        if (needle.empty() || needle.size() > formatName.size()) return false;
        for (size_t i = 0; i + needle.size() <= formatName.size(); ++i) {
            bool match = true;
            for (size_t j = 0; j < needle.size(); ++j) {
                wchar_t c = formatName[i + j];
                if (c >= L'A' && c <= L'Z') c = static_cast<wchar_t>(c - L'A' + L'a');
                if (c != needle[j]) {
                    match = false;
                    break;
                }
            }
            if (match) return true;
        }
        return false;
    };
    auto equalsIgnoreCase = [&](std::wstring_view target) noexcept -> bool {
        if (formatName.size() != target.size()) return false;
        for (size_t i = 0; i < target.size(); ++i) {
            wchar_t c = formatName[i];
            if (c >= L'A' && c <= L'Z') c = static_cast<wchar_t>(c - L'A' + L'a');
            if (c != target[i]) return false;
        }
        return true;
    };
    return equalsIgnoreCase(L"csv") ||
           equalsIgnoreCase(L"xltable") ||
           containsIgnoreCase(L"xml spreadsheet") ||
           containsIgnoreCase(L"biff12") ||
           containsIgnoreCase(L"biff8") ||
           containsIgnoreCase(L"biff5") ||
           containsIgnoreCase(L"biff4") ||
           containsIgnoreCase(L"biff3") ||
           containsIgnoreCase(L"spreadsheet") ||
           containsIgnoreCase(L"kingsoft.et") ||
           containsIgnoreCase(L"wps.et") ||
           containsIgnoreCase(L"wps_et") ||
           containsIgnoreCase(L"etworkbook") ||
           containsIgnoreCase(L"et_sheet") ||
           containsIgnoreCase(L"excel");
}

ClipboardManager::ClipboardCaptureDecision ClipboardManager::decideClipboardCapturePolicy(
    const std::vector<UINT>& formatOrder,
    const ClipboardFormatSummary& summary,
    std::string_view sourceProcessExeName,
    bool captureImages,
    bool captureFiles) noexcept {
    // 1. Tools3000 贴图元数据始终走极速图片直通
    if (captureImages && summary.hasPinMeta) {
        return ClipboardCaptureDecision::CaptureImage;
    }

    // 2. 电子表格单元格保护红线（WPS 表格 / Microsoft Excel / LibreOffice Calc）：
    //    复制单元格时源进程会同时声明 PNG / CF_DIB / HTML Format / Biff8 / XML Spreadsheet 与 CF_UNICODETEXT，
    //    其中位图与 HTML 常采用 Delayed Rendering (WM_RENDERFORMAT)。
    //    一旦外部监听器调用 GetClipboardData(PNG/CF_DIB/HTML)，不仅会把纯数字误录为图片，
    //    还会打断 WPS 内部原生单元格复制态导致 Ctrl+V 退化贴出残缺 HTML 源码。
    //    注意：若用户在表格中复制的是纯图表或插入的图片，剪贴板不含 CF_UNICODETEXT，仍会走下方 CaptureImage！
    const bool isSpreadsheetCells =
        summary.hasUnicodeText &&
        (summary.hasSpreadsheetFormat || isSpreadsheetProcessName(sourceProcessExeName));
    if (isSpreadsheetCells) {
        return ClipboardCaptureDecision::CapturePlainTextOnly;
    }

    // 3. 图片优先判断：携带压缩 PNG 或位图格式排在文本格式之前 -> 采集图片
    if (captureImages && (summary.hasPng || summary.hasDib)) {
        if (summary.hasPng) {
            return ClipboardCaptureDecision::CaptureImage;
        }
        bool textFirst = false;
        bool bitmapFirst = false;
        for (const UINT fmt : formatOrder) {
            if (fmt == CF_UNICODETEXT || fmt == CF_TEXT || fmt == CF_OEMTEXT) {
                textFirst = true;
                break;
            }
            if (fmt == CF_DIBV5 || fmt == CF_DIB || fmt == CF_BITMAP) {
                bitmapFirst = true;
                break;
            }
        }
        if (bitmapFirst || !textFirst) {
            return ClipboardCaptureDecision::CaptureImage;
        }
    }

    // 4. 文件列表（CF_HDROP）
    if (captureFiles && summary.hasFiles) {
        return ClipboardCaptureDecision::CaptureFiles;
    }

    // 5. 普通文本与富文本（浏览器/Word/IDE）
    if (summary.hasUnicodeText) {
        return ClipboardCaptureDecision::CaptureRichText;
    }

    return ClipboardCaptureDecision::CapturePlainTextOnly;
}

bool ClipboardManager::isValidCfHtmlPayload(std::string_view rawBytes) noexcept {
    if (rawBytes.empty() || rawBytes.size() > kMaxRichTextBytes) {
        return false;
    }

    auto parseHeaderInt = [&](std::string_view key, size_t& outVal) noexcept -> bool {
        const size_t pos = rawBytes.find(key);
        if (pos == std::string_view::npos || pos > 1024u) {
            return false;
        }
        size_t i = pos + key.size();
        while (i < rawBytes.size() && (rawBytes[i] == ' ' || rawBytes[i] == '\t')) ++i;
        if (i >= rawBytes.size() || rawBytes[i] < '0' || rawBytes[i] > '9') {
            return false;
        }
        size_t val = 0;
        while (i < rawBytes.size() && rawBytes[i] >= '0' && rawBytes[i] <= '9') {
            val = val * 10u + static_cast<size_t>(rawBytes[i] - '0');
            if (val > rawBytes.size()) {
                return false;
            }
            ++i;
        }
        outVal = val;
        return true;
    };

    size_t startFrag = 0;
    size_t endFrag = 0;
    if (!parseHeaderInt("StartFragment:", startFrag) || !parseHeaderInt("EndFragment:", endFrag)) {
        return false;
    }
    if (startFrag >= endFrag || endFrag > rawBytes.size()) {
        return false;
    }

    size_t startHtml = 0;
    size_t endHtml = 0;
    if (parseHeaderInt("StartHTML:", startHtml) && parseHeaderInt("EndHTML:", endHtml)) {
        if (startHtml >= endHtml || endHtml > rawBytes.size() || startFrag < startHtml || endFrag > endHtml) {
            return false;
        }
    }

    // 检查片段起点是否因源进程偏移错位 1 字节丢掉了开头 '<'（例如 "table border=0 ...>"）
    std::string_view frag = rawBytes.substr(startFrag, endFrag - startFrag);
    size_t lead = 0;
    while (lead < frag.size() &&
           (frag[lead] == ' ' || frag[lead] == '\t' || frag[lead] == '\r' || frag[lead] == '\n')) {
        ++lead;
    }
    frag.remove_prefix(lead);
    if (frag.empty()) {
        return false;
    }

    if (frag.front() != '<') {
        const size_t gtPos = frag.find('>');
        const size_t ltPos = frag.find('<');
        if (gtPos != std::string_view::npos && gtPos > 2u && (ltPos == std::string_view::npos || gtPos < ltPos)) {
            const std::string_view head = frag.substr(0, gtPos);
            size_t tagEnd = 0;
            while (tagEnd < head.size() &&
                   ((head[tagEnd] >= 'a' && head[tagEnd] <= 'z') ||
                    (head[tagEnd] >= 'A' && head[tagEnd] <= 'Z') ||
                    (head[tagEnd] >= '0' && head[tagEnd] <= '9'))) {
                ++tagEnd;
            }
            if (tagEnd > 0 && tagEnd < head.size() &&
                (head[tagEnd] == ' ' || head[tagEnd] == '\t' || head[tagEnd] == '\r' || head[tagEnd] == '\n') &&
                head.find('=', tagEnd) != std::string_view::npos) {
                std::string tagLower;
                tagLower.reserve(tagEnd);
                for (size_t k = 0; k < tagEnd; ++k) {
                    const char ch = head[k];
                    tagLower.push_back((ch >= 'A' && ch <= 'Z') ? static_cast<char>(ch - 'A' + 'a') : ch);
                }
                static constexpr std::array<std::string_view, 15> kCommonHtmlTags = {
                    "table", "tr", "td", "th", "tbody", "thead", "tfoot",
                    "colgroup", "col", "div", "span", "p", "html", "body", "style"
                };
                for (const auto knownTag : kCommonHtmlTags) {
                    if (tagLower == knownTag) {
                        return false;
                    }
                }
            }
        }
    }

    return true;
}

bool ClipboardManager::shouldPreferTextOverDelayedDib(
    const std::vector<UINT>& formatOrder,
    UINT fmtPng,
    UINT fmtPinMeta) noexcept {
    // 若剪贴板已携带压缩 PNG 或 Tools3000 贴图元数据，直接走极速 PNG 读取路径，绝不降级为文本
    for (const UINT fmt : formatOrder) {
        if ((fmtPinMeta != 0 && fmt == fmtPinMeta) || (fmtPng != 0 && fmt == fmtPng)) {
            return false;
        }
    }
    // 按源进程写入的格式优先级判断：Excel/Word/IDE/浏览器复制文本或表格时，
    // 文本格式排在位图格式之前且位图常使用 Delayed Rendering，此时必须按文本极速采集，
    // 严禁在 OpenClipboard 锁内调用 GetClipboardData(CF_DIBV5) 强迫源进程同步渲染巨型位图！
    for (const UINT fmt : formatOrder) {
        if (fmt == CF_UNICODETEXT || fmt == CF_TEXT || fmt == CF_OEMTEXT) {
            return true;
        }
        if (fmt == CF_DIBV5 || fmt == CF_DIB || fmt == CF_BITMAP) {
            return false;
        }
    }
    return false;
}

bool ClipboardManager::decodePngBytesTo24bppDib(
    const std::vector<uint8_t>& rawPng,
    std::vector<uint8_t>& outDib) {
    return decodePngBytesTo24bppDibImpl(rawPng, outDib);
}

void ClipboardManager::syncSystemClipboardIfNeeded() {
    if (!m_initialized.load(std::memory_order_acquire) || !m_enabled.load(std::memory_order_acquire)) {
        return;
    }
    if (m_internalBypassDepth.load(std::memory_order_acquire) > 0) {
        return;
    }
    const DWORD seq = GetClipboardSequenceNumber();
    if (seq == 0 || seq == m_lastProcessedSeq) {
        return;
    }
    if (seq == m_suppressedSeq.load(std::memory_order_acquire) ||
        seq == m_lastBypassedSeq.load(std::memory_order_acquire)) {
        return;
    }
    if (tools3000::core::MainThreadDispatcher::instance().isInitialized() &&
        !tools3000::core::MainThreadDispatcher::instance().isOwnerThread()) {
        tools3000::core::MainThreadDispatcher::instance().post([this]() {
            handleClipboardUpdateDebounced();
        });
        return;
    }
    handleClipboardUpdateDebounced();
}

void ClipboardManager::handleClipboardUpdateDebounced() {
    if (!m_initialized.load(std::memory_order_acquire) || !m_enabled.load(std::memory_order_acquire)) {
        return;
    }
    if (m_internalBypassDepth.load(std::memory_order_acquire) > 0) {
        m_openRetryCount = 0;
        return;
    }

    const DWORD seq = GetClipboardSequenceNumber();
    if (seq == 0 || seq == m_lastProcessedSeq) {
        m_openRetryCount = 0;
        return;
    }

    if (seq == m_suppressedSeq.load(std::memory_order_acquire)) {
        m_lastProcessedSeq = seq;
        m_openRetryCount = 0;
        m_suppressedSeq.store(0, std::memory_order_release);
        return;
    }

    // 进程内截图/贴图已通过 EventBus 零拷贝直通入库：彻底跳过二次 OpenClipboard，0 锁争抢！
    if (seq == m_lastBypassedSeq.load(std::memory_order_acquire)) {
        m_lastProcessedSeq = seq;
        m_openRetryCount = 0;
        return;
    }

    const ClipboardSettings snap = getSettings();

    // 1. 来源进程隐私黑名单过滤（先查剪贴板拥有者，回退查当前前台窗口；同时记录真实 exe 路径供后台提取图标）
    ProcessIdentity sourceProc = queryProcessInfoFromHwnd(GetClipboardOwner());
    if (sourceProc.exeName.empty()) {
        sourceProc = queryProcessInfoFromHwnd(GetForegroundWindow());
    }
    if (isExcludedProcessName(sourceProc.exeName, snap.excludedApps)) {
        m_lastProcessedSeq = seq;
        m_openRetryCount = 0;
        return;
    }

    // 2. 纯非阻塞单次尝试打开系统剪贴板（含同进程剪贴板互斥非阻塞试探，严禁在 UI 主线程 Sleep 阻塞消息泵）；
    //    若源软件或本进程其他线程（如 F3 贴图读取）正在持锁，立即交由非阻塞定时器错峰重试，0ms 阻塞。
    tools3000::core::ScopedClipboardSession clipSession;
    if (!clipSession.open(m_listenerHwnd, 1, 0, /*processLockTimeoutMs=*/0)) {
        if (m_listenerHwnd && IsWindow(m_listenerHwnd) && m_openRetryCount < kMaxOpenRetries) {
            static constexpr UINT kRetryDelaysMs[kMaxOpenRetries] = {45, 90, 160, 260, 420};
            const UINT delayMs = kRetryDelaysMs[m_openRetryCount];
            ++m_openRetryCount;
            SetTimer(m_listenerHwnd, IDT_CLIP_DEBOUNCE, delayMs, nullptr);
            LOG_DEBUG("ClipboardManager: clipboard busy, scheduled retry {} in {}ms", m_openRetryCount, delayMs);
        } else {
            LOG_WARN("ClipboardManager: OpenClipboard failed after retries for seq={}", seq);
            m_openRetryCount = 0;
        }
        return;
    }

    m_lastProcessedSeq = seq;
    m_openRetryCount = 0;

    // 3. 严格尊重 Windows 官方隐私协议（密码管理器与文本扩展器临时短语自动免录）
    if ((m_fmtExcludeMonitor != 0 && IsClipboardFormatAvailable(m_fmtExcludeMonitor)) ||
        (m_fmtViewerIgnore != 0 && IsClipboardFormatAvailable(m_fmtViewerIgnore)) ||
        (m_fmtTextExpanderNonce != 0 && IsClipboardFormatAvailable(m_fmtTextExpanderNonce))) {
        return;
    }
    if (m_fmtCanIncludeHistory != 0 && IsClipboardFormatAvailable(m_fmtCanIncludeHistory)) {
        HANDLE hFlag = GetClipboardData(m_fmtCanIncludeHistory);
        if (hFlag) {
            const auto* pVal = static_cast<const DWORD*>(GlobalLock(hFlag));
            const bool forbidden = (pVal != nullptr && *pVal == 0);
            GlobalUnlock(hFlag);
            if (forbidden) return;
        }
    }

    // 3.5 快速遍历剪贴板格式注册顺序（零数据读取、绝不触发 Delayed Rendering），
    //     精确区分「真正复制图片」「WPS/Excel 电子表格单元格」与「普通富文本/网页」。
    std::vector<UINT> formatOrder;
    formatOrder.reserve(16);
    ClipboardFormatSummary fmtSummary{};
    for (UINT fmt = EnumClipboardFormats(0); fmt != 0 && formatOrder.size() < 64; fmt = EnumClipboardFormats(fmt)) {
        formatOrder.push_back(fmt);
        if (fmt == CF_UNICODETEXT) {
            fmtSummary.hasUnicodeText = true;
            fmtSummary.hasPlainText = true;
        } else if (fmt == CF_TEXT || fmt == CF_OEMTEXT) {
            fmtSummary.hasPlainText = true;
        } else if (fmt == CF_HDROP) {
            fmtSummary.hasFiles = true;
        } else if (m_fmtPng != 0 && fmt == m_fmtPng) {
            fmtSummary.hasPng = true;
        } else if (fmt == CF_DIB || fmt == CF_DIBV5 || fmt == CF_BITMAP) {
            fmtSummary.hasDib = true;
        } else if (m_fmtPinMeta != 0 && fmt == m_fmtPinMeta) {
            fmtSummary.hasPinMeta = true;
        } else if (fmt == CF_SYLK || fmt == CF_DIF ||
                   (m_fmtXmlSpreadsheet != 0 && fmt == m_fmtXmlSpreadsheet) ||
                   (m_fmtBiff12 != 0 && fmt == m_fmtBiff12) ||
                   (m_fmtBiff8 != 0 && fmt == m_fmtBiff8) ||
                   (m_fmtBiff5 != 0 && fmt == m_fmtBiff5) ||
                   (m_fmtCsv != 0 && fmt == m_fmtCsv)) {
            fmtSummary.hasSpreadsheetFormat = true;
        }
    }

    // 兜底识别未列入固定 ID 表的第三方/WPS 私有表格剪贴板格式名（仅读取注册名，0 次 GetClipboardData 调用）
    if (!fmtSummary.hasSpreadsheetFormat && fmtSummary.hasUnicodeText &&
        (fmtSummary.hasPng || fmtSummary.hasDib || (m_fmtHtml != 0 && IsClipboardFormatAvailable(m_fmtHtml)))) {
        wchar_t fmtNameBuf[128]{};
        for (const UINT fmt : formatOrder) {
            if (fmt < 0xC000u) continue;
            const int nLen = GetClipboardFormatNameW(fmt, fmtNameBuf, static_cast<int>(std::size(fmtNameBuf)));
            if (nLen > 0 && isSpreadsheetFormatName(std::wstring_view(fmtNameBuf, static_cast<size_t>(nLen)))) {
                fmtSummary.hasSpreadsheetFormat = true;
                break;
            }
        }
    }

    const ClipboardCaptureDecision captureDecision = decideClipboardCapturePolicy(
        formatOrder, fmtSummary, sourceProc.exeName, snap.captureImages, snap.captureFiles);

    PendingCaptureTask task{};
    task.sourceApp = std::move(sourceProc.exeName);
    task.sourceExePath = std::move(sourceProc.exePath);

    // 4. 按零侵入策略分支抓取：图片 -> 文件列表 -> 文本（含电子表格纯文本隔离与 CF_HTML 完整性校验）
    if (captureDecision == ClipboardCaptureDecision::CaptureImage) {
        // 零主线程卡顿架构：严禁在 UI 主线程持系统剪贴板锁调用 GetClipboardData(PNG/CF_DIB)！
        // 既避免外部进程 Delayed Rendering (WM_RENDERFORMAT) 冻结主线程，
        // 又彻底让出用户 Ctrl+C 复制大图后紧接 Ctrl+V 的黄金窗口，交由后台线程错峰无感抓取！
        task.kind = 1; // Image
        task.deferredExternalImageRead = true;
        task.expectedSeq = seq;
        task.maxImageBytes = static_cast<size_t>(snap.maxImageMb) * 1024u * 1024u;
        enqueueTask(std::move(task));
        return;
    }

    if (captureDecision == ClipboardCaptureDecision::CaptureFiles && IsClipboardFormatAvailable(CF_HDROP)) {
        HANDLE hDrop = GetClipboardData(CF_HDROP);
        if (hDrop) {
            const UINT count = DragQueryFileW(static_cast<HDROP>(hDrop), 0xFFFFFFFFu, nullptr, 0);
            if (count > 0 && count <= 500) {
                std::ostringstream oss;
                for (UINT i = 0; i < count; ++i) {
                    const UINT chars = DragQueryFileW(static_cast<HDROP>(hDrop), i, nullptr, 0);
                    if (chars == 0 || chars > 32768) continue;
                    std::wstring filePath(chars, L'\0');
                    DragQueryFileW(static_cast<HDROP>(hDrop), i, filePath.data(), chars + 1);
                    if (i > 0) oss << '\n';
                    oss << tools3000::core::WinUtils::wstringToUtf8(filePath);
                }
                task.textUtf8 = oss.str();
                if (!task.textUtf8.empty()) {
                    task.kind = 2; // Files
                    enqueueTask(std::move(task));
                    return;
                }
            }
        }
    }

    if (IsClipboardFormatAvailable(CF_UNICODETEXT)) {
        HANDLE hText = GetClipboardData(CF_UNICODETEXT);
        if (hText) {
            const auto* wptr = static_cast<const wchar_t*>(GlobalLock(hText));
            if (wptr) {
                const SIZE_T maxChars = GlobalSize(hText) / sizeof(wchar_t);
                const size_t safeLen = wcsnlen(wptr, (std::min<size_t>)(maxChars, 262144u));
                const std::wstring wtext(wptr, safeLen);
                GlobalUnlock(hText);
                task.textUtf8 = tools3000::core::WinUtils::wstringToUtf8(wtext);
                if (!task.textUtf8.empty()) {
                    // 仅非电子表格的普通富文本来源才拉取 CF_HTML / CF_RTF；
                    // 电子表格单元格（CapturePlainTextOnly）严格跳过延迟渲染 HTML/RTF，
                    // 既不打断 WPS/Excel 内部复制态，又避免历史回贴带出残缺 HTML 表格源码。
                    if (captureDecision == ClipboardCaptureDecision::CaptureRichText) {
                        auto grabNullTermBytes = [](UINT fmt, std::vector<uint8_t>& out) {
                            if (fmt == 0 || !IsClipboardFormatAvailable(fmt)) return;
                            HANDLE hData = GetClipboardData(fmt);
                            if (!hData) return;
                            const SIZE_T rawSz = GlobalSize(hData);
                            if (rawSz == 0 || rawSz > kMaxRichTextBytes) return;
                            const auto* bytes = static_cast<const uint8_t*>(GlobalLock(hData));
                            if (!bytes) return;
                            const size_t actualLen = strnlen(reinterpret_cast<const char*>(bytes), static_cast<size_t>(rawSz));
                            if (actualLen > 0 && actualLen <= kMaxRichTextBytes) {
                                out.assign(bytes, bytes + actualLen);
                            }
                            GlobalUnlock(hData);
                        };
                        grabNullTermBytes(m_fmtHtml, task.rawHtmlBytes);
                        if (!task.rawHtmlBytes.empty() &&
                            !isValidCfHtmlPayload(std::string_view(
                                reinterpret_cast<const char*>(task.rawHtmlBytes.data()),
                                task.rawHtmlBytes.size()))) {
                            task.rawHtmlBytes.clear();
                        }
                        grabNullTermBytes(m_fmtRtf, task.rawRtfBytes);
                    }

                    task.kind = 0; // Text (Rust 内核会自动升级识别 #HEX/rgb() 为 Color)
                    enqueueTask(std::move(task));
                    return;
                }
            }
        }
    }
}

void ClipboardManager::enqueueTask(PendingCaptureTask&& task) {
    {
        std::lock_guard<std::mutex> lock(m_queueMutex);
        while (m_queue.size() >= kMaxPendingQueueItems) {
            m_queue.pop_front();
        }
        m_queue.push_back(std::move(task));
    }
    m_queueCv.notify_one();
}

void ClipboardManager::workerLoop(std::stop_token st) {
    const HRESULT hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    const bool comInit = SUCCEEDED(hr);

    while (!st.stop_requested()) {
        bool needDeferredLoad = false;
        PendingCaptureTask task{};
        bool hasTask = false;
        {
            std::unique_lock<std::mutex> lock(m_queueMutex);
            m_queueCv.wait(lock, st, [this]() {
                return !m_queue.empty() ||
                       (m_storeLoadRequested.load(std::memory_order_acquire) &&
                        !m_storeReady.load(std::memory_order_acquire));
            });
            if (st.stop_requested()) break;
            if (!m_storeReady.load(std::memory_order_acquire)) {
                needDeferredLoad = true;
            } else if (!m_queue.empty()) {
                task = std::move(m_queue.front());
                m_queue.pop_front();
                hasTask = true;
            }
        }
        if (needDeferredLoad) {
            const bool ok = loadStoreOnCurrentThread(true);
            if (ok && !st.stop_requested()) {
                const auto s = getSettings();
                (void)t3k_clip_prune(static_cast<uint32_t>(s.maxItems), static_cast<uint32_t>(s.maxDays));
                notifyChanged({{"storeReady", true}});
            }
            continue;
        }
        if (!hasTask) continue;
        const bool heavyTask =
            (task.kind == 1) ||
            (task.rawDibBytes.capacity() >= 65536u) ||
            (task.rawPngBytes.capacity() >= 65536u) ||
            (task.rawHtmlBytes.capacity() >= 65536u) ||
            (task.rawRtfBytes.capacity() >= 65536u) ||
            (task.textUtf8.capacity() >= 65536u);
        try {
            processTask(task, st);
        } catch (const std::exception& e) {
            LOG_WARN("ClipboardManager: worker task failed: {}", e.what());
        } catch (...) {
            LOG_WARN("ClipboardManager: worker task unknown error");
        }
        // 立即析构释放大块位图/富文本缓冲，并在队列排空后预约静默冷态堆紧缩与工作集回收
        task = PendingCaptureTask{};
        if (heavyTask) {
            bool queueEmpty = false;
            {
                std::lock_guard<std::mutex> lock(m_queueMutex);
                queueEmpty = m_queue.empty();
            }
            if (queueEmpty) {
                tools3000::core::WinUtils::scheduleQuietIdleTrim(2800);
            }
        }
    }

    if (comInit) {
        CoUninitialize();
    }
}

bool ClipboardManager::fetchDeferredExternalImage(PendingCaptureTask& task, std::stop_token st) {
    if (st.stop_requested() || task.expectedSeq == 0) return false;

    // 温和错峰 70ms（可被程序退出瞬间中断），避开用户 Ctrl+C 复制大图后紧接 Ctrl+V 的黄金抢锁窗口
    {
        std::unique_lock<std::mutex> waitLock(m_queueMutex);
        (void)m_queueCv.wait_for(waitLock, st, std::chrono::milliseconds(70), [&]() {
            return st.stop_requested() || GetClipboardSequenceNumber() != task.expectedSeq;
        });
    }
    if (st.stop_requested()) return false;

    auto isStillTargetSeq = [&]() -> bool {
        if (m_internalBypassDepth.load(std::memory_order_acquire) > 0) return false;
        const DWORD nowSeq = GetClipboardSequenceNumber();
        if (nowSeq != task.expectedSeq) return false;
        if (nowSeq == m_suppressedSeq.load(std::memory_order_acquire) ||
            nowSeq == m_lastBypassedSeq.load(std::memory_order_acquire)) {
            return false;
        }
        return true;
    };
    if (!isStillTargetSeq()) return false;

    static constexpr int kRetryDelaysMs[4] = {45, 90, 150, 220};
    tools3000::core::ScopedClipboardSession clipSession;
    for (int attempt = 0; attempt <= 4 && !st.stop_requested(); ++attempt) {
        if (!isStillTargetSeq()) return false;
        if (clipSession.open(nullptr, 1, 0, /*processLockTimeoutMs=*/0)) {
            break;
        }
        if (attempt < 4) {
            std::unique_lock<std::mutex> waitLock(m_queueMutex);
            (void)m_queueCv.wait_for(
                waitLock, st, std::chrono::milliseconds(kRetryDelaysMs[attempt]),
                [&]() { return st.stop_requested() || GetClipboardSequenceNumber() != task.expectedSeq; });
        }
    }
    if (!clipSession.isOpen()) {
        LOG_DEBUG("ClipboardManager: deferred external image skipped because clipboard remained busy (seq={})",
                  task.expectedSeq);
        return false;
    }

    if (!isStillTargetSeq()) return false;

    const size_t maxImgBytes = task.maxImageBytes > 0
        ? task.maxImageBytes
        : static_cast<size_t>(getSettings().maxImageMb) * 1024u * 1024u;

    if (m_fmtPng != 0 && IsClipboardFormatAvailable(m_fmtPng)) {
        HANDLE hPng = GetClipboardData(m_fmtPng);
        if (hPng) {
            const SIZE_T sz = GlobalSize(hPng);
            if (sz > 24 && sz <= maxImgBytes) {
                const void* ptr = GlobalLock(hPng);
                if (ptr) {
                    task.rawPngBytes.resize(sz);
                    std::memcpy(task.rawPngBytes.data(), ptr, sz);
                    GlobalUnlock(hPng);
                    return true;
                }
            }
        }
    }

    if (IsClipboardFormatAvailable(CF_DIB) || IsClipboardFormatAvailable(CF_DIBV5)) {
        const UINT fmt = IsClipboardFormatAvailable(CF_DIB) ? CF_DIB : CF_DIBV5;
        HANDLE hDib = GetClipboardData(fmt);
        if (hDib) {
            const SIZE_T sz = GlobalSize(hDib);
            const size_t maxRawDib = (std::min)(maxImgBytes * 4u, static_cast<size_t>(96u * 1024u * 1024u));
            if (sz >= sizeof(BITMAPINFOHEADER) && sz <= maxRawDib) {
                const void* ptr = GlobalLock(hDib);
                if (ptr) {
                    task.rawDibBytes.resize(sz);
                    std::memcpy(task.rawDibBytes.data(), ptr, sz);
                    GlobalUnlock(hDib);
                    return true;
                }
            }
        }
    }
    return false;
}

void ClipboardManager::processTask(PendingCaptureTask& task, std::stop_token st) {
    const ClipboardSettings snap = getSettings();
    uint64_t addedId = 0;

    if (task.kind == 1) {
        if (task.deferredExternalImageRead) {
            if (!fetchDeferredExternalImage(task, st)) {
                return;
            }
        }
        std::vector<uint8_t> pngBytes;
        uint32_t imgW = 0;
        uint32_t imgH = 0;
        if (!task.rawPngBytes.empty()) {
            if (!probePngDimensions(task.rawPngBytes, imgW, imgH)) return;
            pngBytes = std::move(task.rawPngBytes);
        } else if (!task.rawDibBytes.empty()) {
            if (!encodeDibToPngBytes(task.rawDibBytes, pngBytes, imgW, imgH)) return;
        } else {
            return;
        }

        const size_t maxImgBytes = static_cast<size_t>(snap.maxImageMb) * 1024u * 1024u;
        if (pngBytes.empty() || pngBytes.size() > maxImgBytes) return;

        const std::string hashHex = fnv1a128Hex(pngBytes.data(), pngBytes.size());
        const std::string stem = hashHex.substr(0, 20);
        const std::string fileName = stem + ".png";
        const std::filesystem::path blobPath = getBlobsDir() / tools3000::core::WinUtils::utf8ToWstring(fileName);

        std::error_code ec;
        if (!std::filesystem::exists(blobPath, ec)) {
            std::filesystem::create_directories(blobPath.parent_path(), ec);
            const std::filesystem::path tmpPath = blobPath.wstring() + L".tmp";
            {
                std::ofstream ofs(tmpPath, std::ios::binary | std::ios::trunc);
                if (!ofs) return;
                ofs.write(reinterpret_cast<const char*>(pngBytes.data()),
                          static_cast<std::streamsize>(pngBytes.size()));
            }
            std::filesystem::rename(tmpPath, blobPath, ec);
            if (ec) {
                std::filesystem::remove(tmpPath, ec);
                if (!std::filesystem::exists(blobPath, ec)) return;
            }
        }

        // 高清大图同步生成 360px 轻量 JPEG 缩略图供列表快速解码，原图 PNG 保持 100% 无损供详情预览与粘贴
        constexpr uint32_t kThumbMaxEdgePx = 360;
        if (imgW > kThumbMaxEdgePx || imgH > kThumbMaxEdgePx) {
            const std::filesystem::path thumbPath =
                getBlobsDir() / tools3000::core::WinUtils::utf8ToWstring(stem + "_thumb.jpg");
            std::error_code tec;
            if (!std::filesystem::exists(thumbPath, tec)) {
                std::vector<uint8_t> jpegBytes;
                if (encodePngToThumbnailJpeg(pngBytes, kThumbMaxEdgePx, jpegBytes) && !jpegBytes.empty()) {
                    const std::filesystem::path thumbTmp = thumbPath.wstring() + L".tmp";
                    {
                        std::ofstream tofs(thumbTmp, std::ios::binary | std::ios::trunc);
                        if (tofs) {
                            tofs.write(reinterpret_cast<const char*>(jpegBytes.data()),
                                       static_cast<std::streamsize>(jpegBytes.size()));
                        }
                    }
                    std::filesystem::rename(thumbTmp, thumbPath, tec);
                    if (tec) {
                        std::filesystem::remove(thumbTmp, tec);
                    }
                }
            }
        }

        addedId = t3k_clip_add_item_with_group(
            1,
            "",
            fileName.c_str(),
            imgW,
            imgH,
            hashHex.c_str(),
            task.sourceApp.c_str(),
            static_cast<uint64_t>(pngBytes.size()),
            static_cast<uint32_t>(snap.maxItems),
            static_cast<uint32_t>(snap.maxDays),
            "",
            "",
            task.sourceGroupKey.c_str(),
            task.replaceSameGroup ? 1 : 0);
    } else {
        if (task.textUtf8.empty()) return;
        auto persistRichBlob = [&](const std::vector<uint8_t>& bytes, const char* prefix, const char* ext) -> std::string {
            if (bytes.empty() || bytes.size() > kMaxRichTextBytes) return {};
            const std::string h = fnv1a128Hex(bytes.data(), bytes.size());
            const std::string name = std::string(prefix) + h.substr(0, 20) + ext;
            const std::filesystem::path p = getBlobsDir() / tools3000::core::WinUtils::utf8ToWstring(name);
            std::error_code ec;
            if (!std::filesystem::exists(p, ec)) {
                std::filesystem::create_directories(p.parent_path(), ec);
                const std::filesystem::path tmp = p.wstring() + L".tmp";
                {
                    std::ofstream ofs(tmp, std::ios::binary | std::ios::trunc);
                    if (!ofs) return {};
                    ofs.write(reinterpret_cast<const char*>(bytes.data()),
                              static_cast<std::streamsize>(bytes.size()));
                }
                std::filesystem::rename(tmp, p, ec);
                if (ec) {
                    std::filesystem::remove(tmp, ec);
                    if (!std::filesystem::exists(p, ec)) return {};
                }
            }
            return name;
        };

        const std::string htmlFile = persistRichBlob(task.rawHtmlBytes, "h_", ".html");
        const std::string rtfFile = persistRichBlob(task.rawRtfBytes, "r_", ".rtf");

        addedId = t3k_clip_add_item(
            task.kind,
            task.textUtf8.c_str(),
            "",
            0,
            0,
            "",
            task.sourceApp.c_str(),
            static_cast<uint64_t>(task.textUtf8.size()),
            static_cast<uint32_t>(snap.maxItems),
            static_cast<uint32_t>(snap.maxDays),
            htmlFile.c_str(),
            rtfFile.c_str());
    }

    if (addedId > 0) {
        if (!task.sourceApp.empty() && !task.sourceExePath.empty()) {
            recordSourceAppMetadataForPath(task.sourceApp, task.sourceExePath);
        }
        if (m_pasteQueue.isRecordingFast()) {
            const auto stored = getItem(addedId);
            if (stored.is_object()) {
                PasteQueueItem qi{};
                qi.historyId = addedId;
                qi.kind = stored.value("kind", "text");
                qi.preview = stored.value("preview", "");
                if (qi.preview.empty()) {
                    qi.preview = stored.value("text", "");
                }
                qi.colorHex = stored.value("colorHex", "");
                qi.imageWidth = stored.value("imageWidth", 0u);
                qi.imageHeight = stored.value("imageHeight", 0u);
                m_pasteQueue.appendItem(std::move(qi));
            }
        }
        notifyChanged({{"id", addedId}, {"kind", task.kind}});
    }
}

void ClipboardManager::setChangeNotifier(std::function<void(const std::string&)> cb) {
    std::lock_guard<std::mutex> lock(m_notifierMutex);
    m_changeNotifier = std::move(cb);
}

void ClipboardManager::setTargetFocusRestorer(std::function<void(HWND)> cb) {
    std::lock_guard<std::mutex> lock(m_notifierMutex);
    m_targetFocusRestorer = std::move(cb);
}

bool ClipboardManager::isTransientInternalOverlayClass(std::wstring_view className) noexcept {
    if (className.empty()) return false;
    // 允许作为粘贴目标的同进程交互窗（设置/搜索/解锁/OCR 结果）绝不在此名单中；
    // 仅屏蔽瞬态全屏遮罩、浮层、提示条、托盘与贴图覆盖层，杜绝截屏 F1 或气泡污染粘贴目标句柄。
    return className == L"Tools3000_CaptureOverlay" ||
           className == L"Tools3000_ShortcutHint" ||
           className == L"Tools3000_ShortcutHintOverlay" ||
           className == L"Tools3000_Toast" ||
           className == L"Tools3000_ToastOverlay" ||
           className == L"Tools3000_Spotlight" ||
           className == L"Tools3000_SpotlightOverlay" ||
           className == L"Tools3000_RecordingIndicator" ||
           className == L"Tools3000_GestureOverlay" ||
           className == L"Tools3000_GestureTrail" ||
           className == L"Tools3000_Keycast" ||
           className == L"Tools3000_KeycastOverlay" ||
           className == L"Tools3000_PinGroupBar" ||
           className == L"Tools3000_PinGroupBarOverlay" ||
           className == L"Tools3000_PinGroupInlineEditPopup" ||
           className == L"Tools3000_PinWindow" ||
           className == L"Tools3000_PinContextMenu" ||
           className == L"Tools3000_PinContextMenuRoot" ||
           className == L"Tools3000_PinContextMenuSub" ||
           className == L"Tools3000_RadialMenu" ||
           className == L"Tools3000_QuickLook" ||
           className == L"Tools3000_ScrollCapture" ||
           className == L"Tools3000_ClipboardWindow" ||
           className == L"Tools3000_PasteQueueOverlay" ||
           className == L"Progman" ||
           className == L"WorkerW" ||
           className == L"NotifyIconOverflowWindow" ||
           className == L"TopLevelWindowForOverflowXamlIsland";
}

bool ClipboardManager::isDesktopShellClass(std::wstring_view className) noexcept {
    return className == L"Progman" || className == L"WorkerW";
}

namespace {

std::atomic<HWND> g_activeClipboardPopupHwnd{nullptr};

bool equalsIgnoreCaseAsciiWide(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        const wchar_t ca = (a[i] >= L'A' && a[i] <= L'Z') ? static_cast<wchar_t>(a[i] - L'A' + L'a') : a[i];
        const wchar_t cb = (b[i] >= L'A' && b[i] <= L'Z') ? static_cast<wchar_t>(b[i] - L'A' + L'a') : b[i];
        if (ca != cb) return false;
    }
    return true;
}

bool startsWithIgnoreCaseAsciiWide(std::wstring_view str, std::wstring_view prefix) noexcept {
    if (str.size() < prefix.size()) return false;
    return equalsIgnoreCaseAsciiWide(str.substr(0, prefix.size()), prefix);
}

std::wstring queryWindowClassNameWide(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return {};
    wchar_t cls[96]{};
    const int len = GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls)));
    if (len <= 0) return {};
    return std::wstring(cls, static_cast<size_t>(len));
}

}  // namespace

bool ClipboardManager::isNativeNonOleEditClass(std::wstring_view className) noexcept {
    if (className.empty()) return false;
    return equalsIgnoreCaseAsciiWide(className, L"Edit") ||
           equalsIgnoreCaseAsciiWide(className, L"TEdit") ||
           equalsIgnoreCaseAsciiWide(className, L"TInplaceEdit") ||
           equalsIgnoreCaseAsciiWide(className, L"TUnicodeEdit") ||
           equalsIgnoreCaseAsciiWide(className, L"ThunderRT6TextBox") ||
           equalsIgnoreCaseAsciiWide(className, L"UIRenameEdit") ||
           startsWithIgnoreCaseAsciiWide(className, L"WindowsForms10.EDIT");
}

bool ClipboardManager::isInlineEditControlClass(std::wstring_view className) noexcept {
    if (isNativeNonOleEditClass(className)) {
        return true;
    }
    return startsWithIgnoreCaseAsciiWide(className, L"RichEdit") ||
           equalsIgnoreCaseAsciiWide(className, L"RICHEDIT50W") ||
           equalsIgnoreCaseAsciiWide(className, L"RichEditD2DPT") ||
           equalsIgnoreCaseAsciiWide(className, L"Msftedit") ||
           equalsIgnoreCaseAsciiWide(className, L"QLineEdit");
}

bool ClipboardManager::isPointNearInlineEditRect(POINT pt, const RECT& editRect, int padPx) noexcept {
    if (editRect.right <= editRect.left || editRect.bottom <= editRect.top) {
        return false;
    }
    const int pad = (std::max)(0, padPx);
    return pt.x >= (editRect.left - pad) &&
           pt.x <= (editRect.right + pad) &&
           pt.y >= (editRect.top - pad) &&
           pt.y <= (editRect.bottom + pad);
}

bool ClipboardManager::isSingleLineInlineEditRect(const RECT& editRect, float dpiScale) noexcept {
    const LONG w = editRect.right - editRect.left;
    const LONG h = editRect.bottom - editRect.top;
    if (w < 8 || h < 8) {
        return false;
    }
    const float safeScale = std::clamp(dpiScale, 1.0f, 4.0f);
    const LONG maxSingleLineHeight = static_cast<LONG>(std::lround(110.0f * safeScale));
    return h <= maxSingleLineHeight;
}

bool ClipboardManager::shouldPreserveFocusedInlineEditOnDrop(
    bool targetAlreadyForeground,
    bool hasFocusedInlineEdit,
    const RECT& editScreenRect,
    POINT dropScreenPt,
    float dpiScale,
    bool requireSingleLineHeight) noexcept {
    if (!targetAlreadyForeground || !hasFocusedInlineEdit) {
        return false;
    }
    if (requireSingleLineHeight && !isSingleLineInlineEditRect(editScreenRect, dpiScale)) {
        return false;
    }
    const float safeScale = std::clamp(dpiScale, 1.0f, 4.0f);
    const int padPx = static_cast<int>(std::lround(18.0f * safeScale));
    return isPointNearInlineEditRect(dropScreenPt, editScreenRect, padPx);
}

bool ClipboardManager::queryActiveInlineEditInWindow(HWND rootHwnd, ActiveInlineEditInfo& outInfo) noexcept {
    outInfo = ActiveInlineEditInfo{};
    if (!rootHwnd || !IsWindow(rootHwnd) || !IsWindowVisible(rootHwnd)) {
        return false;
    }

    DWORD rootPid = 0;
    const DWORD tid = GetWindowThreadProcessId(rootHwnd, &rootPid);
    if (tid == 0) {
        return false;
    }

    GUITHREADINFO gui{};
    gui.cbSize = sizeof(gui);
    if (!GetGUIThreadInfo(tid, &gui)) {
        return false;
    }

    const std::wstring rootCls = queryWindowClassNameWide(rootHwnd);
    const bool rootIsDesktop = isDesktopShellClass(rootCls);

    auto inspectCandidate = [&](HWND candidateHwnd) -> bool {
        if (!candidateHwnd || !IsWindow(candidateHwnd) || !IsWindowVisible(candidateHwnd)) {
            return false;
        }
        const std::wstring cls = queryWindowClassNameWide(candidateHwnd);
        if (!isInlineEditControlClass(cls)) {
            return false;
        }
        const HWND candRoot = GetAncestor(candidateHwnd, GA_ROOT);
        bool belongs = (candidateHwnd == rootHwnd) || (candRoot == rootHwnd) || IsChild(rootHwnd, candidateHwnd);
        if (!belongs && rootIsDesktop && candRoot != nullptr) {
            DWORD candPid = 0;
            GetWindowThreadProcessId(candRoot, &candPid);
            if (candPid != 0 && candPid == rootPid && isDesktopShellClass(queryWindowClassNameWide(candRoot))) {
                belongs = true;
            }
        }
        if (!belongs) {
            return false;
        }

        RECT rc{};
        if (!GetWindowRect(candidateHwnd, &rc) || rc.right <= rc.left || rc.bottom <= rc.top) {
            return false;
        }

        outInfo.editHwnd = candidateHwnd;
        outInfo.screenRect = rc;
        outInfo.hasCaret = (gui.hwndCaret == candidateHwnd) || ((gui.flags & GUI_CARETBLINKING) != 0);
        outInfo.isNativeNonOleEdit = isNativeNonOleEditClass(cls);
        return true;
    };

    if (inspectCandidate(gui.hwndFocus)) {
        return true;
    }
    if (gui.hwndCaret != gui.hwndFocus && inspectCandidate(gui.hwndCaret)) {
        return true;
    }
    return false;
}

void ClipboardManager::setActiveClipboardPopupHwnd(HWND hwnd) noexcept {
    g_activeClipboardPopupHwnd.store(hwnd, std::memory_order_release);
}

HWND ClipboardManager::activeClipboardPopupHwnd() noexcept {
    return g_activeClipboardPopupHwnd.load(std::memory_order_acquire);
}

bool ClipboardManager::isClipboardPopupHwnd(HWND hwnd) noexcept {
    if (!hwnd) return false;
    const HWND active = g_activeClipboardPopupHwnd.load(std::memory_order_acquire);
    if (active && (hwnd == active || IsChild(active, hwnd))) {
        return true;
    }
    const HWND root = GetAncestor(hwnd, GA_ROOT);
    if (active && root && (root == active || IsChild(active, root))) {
        return true;
    }
    HWND probe = root ? root : hwnd;
    wchar_t cls[64]{};
    if (GetClassNameW(probe, cls, static_cast<int>(std::size(cls))) > 0 &&
        std::wstring_view(cls) == L"Tools3000_ClipboardWindow") {
        return true;
    }
    wchar_t title[64]{};
    if (GetWindowTextW(probe, title, static_cast<int>(std::size(title))) > 0 &&
        std::wstring_view(title) == L"Tools3000_ClipboardUi") {
        return true;
    }
    return false;
}

HWND ClipboardManager::normalizeValidTargetHwnd(HWND candidate, HWND selfHwnd) noexcept {
    if (!candidate || !IsWindow(candidate)) return nullptr;
    HWND root = GetAncestor(candidate, GA_ROOT);
    if (!root || !IsWindow(root)) {
        root = candidate;
    }
    if (selfHwnd && (root == selfHwnd || IsChild(selfHwnd, root))) {
        return nullptr;
    }
    if (isClipboardPopupHwnd(root)) {
        return nullptr;
    }
    if (!IsWindowVisible(root)) {
        return nullptr;
    }
    if (tools3000::core::WinUtils::isTaskbarWindow(root)) {
        return nullptr;
    }
    const LONG_PTR exStyle = GetWindowLongPtrW(root, GWL_EXSTYLE);
    if ((exStyle & WS_EX_NOACTIVATE) != 0) {
        return nullptr;
    }
    wchar_t cls[96]{};
    const int clsLen = GetClassNameW(root, cls, static_cast<int>(std::size(cls)));
    if (clsLen > 0) {
        const std::wstring_view clsView(cls, static_cast<size_t>(clsLen));
        if (isDesktopShellClass(clsView)) {
            // 桌面图标重命名精准放行：空闲桌面依然拒绝（防误贴桌面壁纸），
            // 仅当桌面正处于 F2/慢双击内联 Edit 重命名态时承认为合法目标。
            if (candidate != root && IsWindowVisible(candidate) &&
                isInlineEditControlClass(queryWindowClassNameWide(candidate))) {
                return root;
            }
            ActiveInlineEditInfo editInfo{};
            if (queryActiveInlineEditInWindow(root, editInfo)) {
                return root;
            }
            return nullptr;
        }
        if (isTransientInternalOverlayClass(clsView)) {
            return nullptr;
        }
    }
    return root;
}

HWND ClipboardManager::findFallbackTargetWindowBelow(HWND selfHwnd) noexcept {
    HWND cur = selfHwnd ? GetWindow(selfHwnd, GW_HWNDNEXT) : GetTopWindow(nullptr);
    int scanned = 0;
    while (cur && scanned < 256) {
        ++scanned;
        if (IsWindowVisible(cur) && !IsIconic(cur)) {
            const LONG_PTR exStyle = GetWindowLongPtrW(cur, GWL_EXSTYLE);
            if ((exStyle & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT)) == 0) {
                const std::wstring curCls = queryWindowClassNameWide(cur);
                if (!isDesktopShellClass(curCls)) {
                    if (HWND valid = normalizeValidTargetHwnd(cur, selfHwnd)) {
                        RECT rc{};
                        if (GetWindowRect(valid, &rc) &&
                            (rc.right - rc.left) >= 60 && (rc.bottom - rc.top) >= 40) {
                            return valid;
                        }
                    }
                }
            }
        }
        cur = GetWindow(cur, GW_HWNDNEXT);
    }
    return nullptr;
}

bool ClipboardManager::isTargetForegroundActive(HWND targetHwnd) noexcept {
    if (!targetHwnd || !IsWindow(targetHwnd)) return false;
    const HWND fg = GetForegroundWindow();
    if (!fg) return false;
    if (fg == targetHwnd) return true;
    const HWND fgRoot = GetAncestor(fg, GA_ROOT);
    if (fgRoot == targetHwnd) return true;
    const HWND targetRoot = GetAncestor(targetHwnd, GA_ROOT);
    return targetRoot != nullptr && (fg == targetRoot || fgRoot == targetRoot);
}

void ClipboardManager::notifyChanged(const nlohmann::json& payload) {
    tools3000::core::MessageBridge::instance().pushEvent("clipboard:updated", payload);
    std::function<void(const std::string&)> cb;
    {
        std::lock_guard<std::mutex> lock(m_notifierMutex);
        cb = m_changeNotifier;
    }
    if (cb) {
        const std::string envelope = R"({"type":"event","event":"clipboard:updated","data":)" + payload.dump() + "}";
        tools3000::core::MainThreadDispatcher::instance().post([cb = std::move(cb), envelope]() {
            cb(envelope);
        });
    }
}

std::string ClipboardManager::queryItemsRawJson(
    const std::string& query, const std::string& kind, uint32_t limit, uint32_t offset,
    const std::string& groupId, bool excludePinned) const {
    if (!m_initialized.load(std::memory_order_acquire)) {
        return R"({"total":0,"matched":0,"pinnedCount":0,"hiddenPinnedCount":0,"items":[]})";
    }
    if (!m_storeReady.load(std::memory_order_acquire)) {
        triggerDeferredStoreLoad();
        return R"({"total":0,"matched":0,"pinnedCount":0,"hiddenPinnedCount":0,"items":[]})";
    }
    if (!m_storeInitOk.load(std::memory_order_acquire)) {
        return R"({"total":0,"matched":0,"pinnedCount":0,"hiddenPinnedCount":0,"items":[]})";
    }
    std::string raw = consumeRustJsonString(
        t3k_clip_query_json_v2(query.c_str(), kind.c_str(), groupId.c_str(), limit, offset, excludePinned ? 1 : 0));
    if (raw.empty()) {
        return R"({"total":0,"matched":0,"pinnedCount":0,"hiddenPinnedCount":0,"items":[]})";
    }
    return raw;
}

std::string ClipboardManager::getItemRawJson(uint64_t id) const {
    if (!m_initialized.load(std::memory_order_acquire) || id == 0) return {};
    if (!m_storeReady.load(std::memory_order_acquire)) {
        triggerDeferredStoreLoad();
        return {};
    }
    if (!m_storeInitOk.load(std::memory_order_acquire)) return {};
    return consumeRustJsonString(t3k_clip_get_item_json(id));
}

std::string ClipboardManager::listGroupsRawJson() const {
    if (!m_initialized.load(std::memory_order_acquire)) {
        return R"({"groups":[]})";
    }
    if (!m_storeReady.load(std::memory_order_acquire)) {
        triggerDeferredStoreLoad();
        return R"({"groups":[]})";
    }
    if (!m_storeInitOk.load(std::memory_order_acquire)) {
        return R"({"groups":[]})";
    }
    std::string raw = consumeRustJsonString(t3k_clip_list_groups_json());
    return raw.empty() ? R"({"groups":[]})" : raw;
}

bool ClipboardManager::getCachedSourceAppMetadata(const std::string& processExeName, SourceAppMetadata& outMeta) const {
    const std::string key = normalizeProcessKey(processExeName);
    if (key.empty()) return false;
    std::lock_guard<std::mutex> lock(m_appMetaMutex);
    const auto it = m_appMetaCache.find(key);
    if (it == m_appMetaCache.end()) return false;
    outMeta = it->second;
    return !outMeta.displayName.empty() || !outMeta.iconDataUrl.empty() || !outMeta.exePath.empty();
}

std::unordered_map<std::string, SourceAppMetadata> ClipboardManager::resolveSourceAppsMetadata(
    const std::vector<std::string>& rawProcessExeNames,
    size_t maxMissingExtractPerCall) const {
    std::unordered_map<std::string, SourceAppMetadata> out;
    if (rawProcessExeNames.empty()) return out;

    std::vector<std::string> uniqueKeys;
    std::unordered_map<std::string, std::string> rawExeByKey;
    for (const auto& rawApp : rawProcessExeNames) {
        const std::string key = normalizeProcessKey(rawApp);
        if (key.empty()) continue;
        if (rawExeByKey.emplace(key, rawApp).second) {
            uniqueKeys.push_back(key);
        }
    }
    if (uniqueKeys.empty()) return out;

    std::vector<std::string> missingKeys;
    {
        std::lock_guard<std::mutex> lock(m_appMetaMutex);
        for (const auto& key : uniqueKeys) {
            const auto it = m_appMetaCache.find(key);
            if (it != m_appMetaCache.end() &&
                (!it->second.iconDataUrl.empty() || !it->second.displayName.empty() || !it->second.exePath.empty())) {
                out.emplace(key, it->second);
            } else if (m_unresolvedAppKeys.find(key) == m_unresolvedAppKeys.end()) {
                if (maxMissingExtractPerCall == 0 || missingKeys.size() < maxMissingExtractPerCall) {
                    missingKeys.push_back(key);
                }
            }
        }
    }

    if (!missingKeys.empty()) {
        const auto resolvedPaths = resolveProcessPathsBatch(missingKeys);
        std::vector<std::pair<std::string, SourceAppMetadata>> newlyExtracted;
        newlyExtracted.reserve(resolvedPaths.size());
        for (const auto& [key, path] : resolvedPaths) {
            const auto rawIt = rawExeByKey.find(key);
            const std::string rawExe = (rawIt != rawExeByKey.end()) ? rawIt->second : key;
            SourceAppMetadata meta = extractSourceAppMetadataFromPath(rawExe, path);
            if (!meta.displayName.empty() || !meta.iconDataUrl.empty() || !meta.exePath.empty()) {
                newlyExtracted.emplace_back(key, std::move(meta));
            }
        }

        std::lock_guard<std::mutex> lock(m_appMetaMutex);
        bool dirty = false;
        for (auto& [key, meta] : newlyExtracted) {
            m_unresolvedAppKeys.erase(key);
            out.emplace(key, meta);
            if (m_appMetaCache.size() >= kMaxCachedSourceApps &&
                m_appMetaCache.find(key) == m_appMetaCache.end()) {
                m_appMetaCache.erase(m_appMetaCache.begin());
            }
            m_appMetaCache[key] = std::move(meta);
            dirty = true;
        }
        for (const auto& key : missingKeys) {
            if (m_appMetaCache.find(key) == m_appMetaCache.end()) {
                m_unresolvedAppKeys.insert(key);
            }
        }
        if (dirty) {
            persistAppMetadataCacheLocked();
        }
    }
    return out;
}

nlohmann::json ClipboardManager::queryItems(
    const std::string& query, const std::string& kind, uint32_t limit, uint32_t offset,
    const std::string& groupId, bool excludePinned) const {
    if (!m_initialized.load(std::memory_order_acquire)) {
        return {{"total", 0}, {"matched", 0}, {"pinnedCount", 0}, {"hiddenPinnedCount", 0}, {"items", nlohmann::json::array()}};
    }
    if (!m_storeReady.load(std::memory_order_acquire)) {
        triggerDeferredStoreLoad();
        return {{"total", 0}, {"matched", 0}, {"pinnedCount", 0}, {"hiddenPinnedCount", 0}, {"items", nlohmann::json::array()}, {"loading", true}};
    }
    if (!m_storeInitOk.load(std::memory_order_acquire)) {
        return {{"total", 0}, {"matched", 0}, {"pinnedCount", 0}, {"hiddenPinnedCount", 0}, {"items", nlohmann::json::array()}};
    }
    const std::string raw = consumeRustJsonString(
        t3k_clip_query_json_v2(query.c_str(), kind.c_str(), groupId.c_str(), limit, offset, excludePinned ? 1 : 0));
    try {
        auto parsed = nlohmann::json::parse(raw);
        if (parsed.is_object() && parsed.contains("items")) {
            parsed["appMeta"] = buildAppMetadataForItems(parsed["items"]);
        }
        return parsed;
    } catch (...) {
        return {{"total", 0}, {"matched", 0}, {"pinnedCount", 0}, {"hiddenPinnedCount", 0}, {"items", nlohmann::json::array()}, {"appMeta", nlohmann::json::object()}};
    }
}

nlohmann::json ClipboardManager::getItem(uint64_t id) const {
    if (!m_initialized.load(std::memory_order_acquire) || !waitForStoreReady()) return nlohmann::json();
    const std::string raw = consumeRustJsonString(t3k_clip_get_item_json(id));
    if (raw.empty()) return nlohmann::json();
    try {
        return nlohmann::json::parse(raw);
    } catch (...) {
        return nlohmann::json();
    }
}

int ClipboardManager::togglePin(uint64_t id) {
    if (!m_initialized.load(std::memory_order_acquire) || !waitForStoreReady()) return -1;
    const int res = t3k_clip_toggle_pin(id);
    if (res >= 0) {
        notifyChanged({{"id", id}, {"pinned", res == 1}});
    }
    return res;
}

bool ClipboardManager::deleteItem(uint64_t id) {
    if (!m_initialized.load(std::memory_order_acquire) || !waitForStoreReady()) return false;
    auto deletedImgs = capturePendingDeletedImagesForIds({id}, /*skipPinned=*/false, /*fromTrash=*/false);
    const bool ok = t3k_clip_delete_item(id) != 0;
    if (ok) {
        publishDeletedImagesEvent(std::move(deletedImgs));
        notifyChanged({{"deletedId", id}});
    }
    return ok;
}

uint32_t ClipboardManager::deleteItems(const std::vector<uint64_t>& ids, bool skipPinned) {
    if (!m_initialized.load(std::memory_order_acquire) || ids.empty() || !waitForStoreReady()) return 0;
    auto deletedImgs = capturePendingDeletedImagesForIds(ids, skipPinned, /*fromTrash=*/false);
    const uint32_t removed = t3k_clip_delete_items_batch(
        ids.data(), static_cast<uint32_t>(ids.size()), skipPinned ? 1 : 0);
    if (removed > 0) {
        publishDeletedImagesEvent(std::move(deletedImgs));
        notifyChanged({{"batchDeleted", removed}});
    }
    return removed;
}

bool ClipboardManager::updateItemText(uint64_t id, const std::string& newTextUtf8) {
    if (!m_initialized.load(std::memory_order_acquire) || id == 0 || !waitForStoreReady()) return false;
    const bool ok = t3k_clip_update_item_text(id, newTextUtf8.c_str()) != 0;
    if (ok) {
        notifyChanged({{"editedId", id}});
    }
    return ok;
}

nlohmann::json ClipboardManager::listGroups() const {
    if (!m_initialized.load(std::memory_order_acquire)) {
        return {{"groups", nlohmann::json::array()}};
    }
    if (!m_storeReady.load(std::memory_order_acquire)) {
        triggerDeferredStoreLoad();
        return {{"groups", nlohmann::json::array()}};
    }
    if (!m_storeInitOk.load(std::memory_order_acquire)) {
        return {{"groups", nlohmann::json::array()}};
    }
    const std::string raw = consumeRustJsonString(t3k_clip_list_groups_json());
    try {
        return nlohmann::json::parse(raw);
    } catch (...) {
        return {{"groups", nlohmann::json::array()}};
    }
}

nlohmann::json ClipboardManager::createGroup(const std::string& nameUtf8) {
    if (!m_initialized.load(std::memory_order_acquire) || nameUtf8.empty() || !waitForStoreReady()) {
        return nlohmann::json();
    }
    const std::string raw = consumeRustJsonString(t3k_clip_create_group(nameUtf8.c_str()));
    if (raw.empty()) return nlohmann::json();
    try {
        auto grp = nlohmann::json::parse(raw);
        notifyChanged({{"groupsChanged", true}});
        return grp;
    } catch (...) {
        return nlohmann::json();
    }
}

bool ClipboardManager::renameGroup(const std::string& groupId, const std::string& newNameUtf8) {
    if (!m_initialized.load(std::memory_order_acquire) || !waitForStoreReady()) return false;
    const bool ok = t3k_clip_rename_group(groupId.c_str(), newNameUtf8.c_str()) != 0;
    if (ok) {
        notifyChanged({{"groupsChanged", true}});
    }
    return ok;
}

bool ClipboardManager::deleteGroup(const std::string& groupId) {
    if (!m_initialized.load(std::memory_order_acquire) || !waitForStoreReady()) return false;
    const bool ok = t3k_clip_delete_group(groupId.c_str()) != 0;
    if (ok) {
        notifyChanged({{"groupsChanged", true}});
    }
    return ok;
}

uint32_t ClipboardManager::setItemsGroup(const std::vector<uint64_t>& ids, const std::string& groupId) {
    if (!m_initialized.load(std::memory_order_acquire) || ids.empty() || !waitForStoreReady()) return 0;
    const uint32_t updated = t3k_clip_set_items_group(
        ids.data(), static_cast<uint32_t>(ids.size()), groupId.c_str());
    if (updated > 0) {
        notifyChanged({{"groupsChanged", true}, {"updated", updated}});
    }
    return updated;
}

uint32_t ClipboardManager::clearHistory(bool keepPinned) {
    if (!m_initialized.load(std::memory_order_acquire) || !waitForStoreReady()) return 0;
    auto deletedImgs = capturePendingDeletedImagesForClear(keepPinned);
    const uint32_t removed = t3k_clip_clear_history(keepPinned ? 1 : 0);
    if (removed > 0) {
        publishDeletedImagesEvent(std::move(deletedImgs));
    }
    notifyChanged({{"cleared", true}, {"removed", removed}});
    return removed;
}

nlohmann::json ClipboardManager::getStats() const {
    if (!m_initialized.load(std::memory_order_acquire)) {
        return {{"totalCount", 0}, {"pinnedCount", 0}, {"diskBytes", 0}, {"dataDir", ""}};
    }
    if (!m_storeReady.load(std::memory_order_acquire)) {
        triggerDeferredStoreLoad();
        return {{"totalCount", 0}, {"pinnedCount", 0}, {"diskBytes", 0}, {"dataDir", ""}, {"loading", true}};
    }
    if (!m_storeInitOk.load(std::memory_order_acquire)) {
        return {{"totalCount", 0}, {"pinnedCount", 0}, {"diskBytes", 0}, {"dataDir", ""}};
    }
    const std::string raw = consumeRustJsonString(t3k_clip_stats_json());
    try {
        return nlohmann::json::parse(raw);
    } catch (...) {
        return {{"totalCount", 0}, {"pinnedCount", 0}, {"diskBytes", 0}, {"dataDir", ""}};
    }
}

std::filesystem::path ClipboardManager::resolveSafeBlobFile(const std::string& relName) const {
    if (relName.empty() || relName.find("..") != std::string::npos ||
        relName.find('\\') != std::string::npos || relName.find('/') != std::string::npos) {
        return {};
    }
    return getBlobsDir() / tools3000::core::WinUtils::utf8ToWstring(relName);
}

std::filesystem::path ClipboardManager::resolveImageBlobPath(uint64_t id) const {
    const auto item = getItem(id);
    if (!item.is_object()) return {};
    return resolveSafeBlobFile(item.value("imageFile", ""));
}

std::filesystem::path ClipboardManager::getDataDir() const {
    std::lock_guard<std::mutex> lock(m_settingsMutex);
    return m_dataDir;
}

std::filesystem::path ClipboardManager::getBlobsDir() const {
    std::lock_guard<std::mutex> lock(m_settingsMutex);
    return m_blobsDir;
}

bool ClipboardManager::writeTextToSystemClipboard(
    const std::wstring& wtext,
    const std::vector<uint8_t>& htmlBytes,
    const std::vector<uint8_t>& rtfBytes) {
    // 锁外预先分配并填充所有 HGLOBAL，压缩 OpenClipboard 持锁时间至微秒级
    struct OwnedGlobal {
        HGLOBAL h = nullptr;
        ~OwnedGlobal() { if (h) GlobalFree(h); }
        HGLOBAL release() noexcept { HGLOBAL r = h; h = nullptr; return r; }
    };

    OwnedGlobal textMem;
    {
        const size_t bytes = (wtext.size() + 1) * sizeof(wchar_t);
        HGLOBAL hMem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if (!hMem) return false;
        void* dst = GlobalLock(hMem);
        if (!dst) {
            GlobalFree(hMem);
            return false;
        }
        std::memcpy(dst, wtext.c_str(), bytes);
        GlobalUnlock(hMem);
        textMem.h = hMem;
    }

    auto allocNullTerm = [](const std::vector<uint8_t>& raw) -> HGLOBAL {
        if (raw.empty()) return nullptr;
        const bool hasNul = (raw.back() == 0);
        const size_t allocSize = raw.size() + (hasNul ? 0u : 1u);
        HGLOBAL hBuf = GlobalAlloc(GMEM_MOVEABLE, allocSize);
        if (!hBuf) return nullptr;
        auto* p = static_cast<uint8_t*>(GlobalLock(hBuf));
        if (!p) {
            GlobalFree(hBuf);
            return nullptr;
        }
        std::memcpy(p, raw.data(), raw.size());
        if (!hasNul) p[raw.size()] = 0;
        GlobalUnlock(hBuf);
        return hBuf;
    };

    const bool validHtml = !htmlBytes.empty() &&
        isValidCfHtmlPayload(std::string_view(
            reinterpret_cast<const char*>(htmlBytes.data()), htmlBytes.size()));
    OwnedGlobal htmlMem{(m_fmtHtml != 0 && validHtml) ? allocNullTerm(htmlBytes) : nullptr};
    OwnedGlobal rtfMem{m_fmtRtf != 0 ? allocNullTerm(rtfBytes) : nullptr};

    struct InternalBypassGuard {
        ClipboardManager* mgr;
        bool active = true;
        explicit InternalBypassGuard(ClipboardManager* m) noexcept : mgr(m) {
            mgr->beginInternalClipboardBypass();
        }
        void finishAfterClose(bool suppressFinalSeq) noexcept {
            if (!active) return;
            active = false;
            mgr->endInternalClipboardBypass(suppressFinalSeq ? GetClipboardSequenceNumber() : 0);
        }
        ~InternalBypassGuard() {
            if (active) {
                mgr->endInternalClipboardBypass(0);
            }
        }
    } bypassGuard{this};

    bool writeOk = false;
    {
        tools3000::core::ScopedClipboardSession clipSession;
        if (!clipSession.open(m_listenerHwnd, 8, 10)) {
            LOG_WARN("ClipboardManager: OpenClipboard failed when writing text (err={})", clipSession.lastError());
            return false;
        }
        EmptyClipboard();

        if (!SetClipboardData(CF_UNICODETEXT, textMem.h)) {
            return false;
        }
        (void)textMem.release();

        if (htmlMem.h && m_fmtHtml != 0) {
            if (SetClipboardData(m_fmtHtml, htmlMem.h)) {
                (void)htmlMem.release();
            }
        }
        if (rtfMem.h && m_fmtRtf != 0) {
            if (SetClipboardData(m_fmtRtf, rtfMem.h)) {
                (void)rtfMem.release();
            }
        }
        writeOk = true;
    } // 必须先退出作用域完成 CloseClipboard()（Windows 在 CloseClipboard 内合成兼容格式并递增序列号）

    bypassGuard.finishAfterClose(writeOk);
    return writeOk;
}

bool ClipboardManager::writeFilesToSystemClipboard(const std::vector<std::wstring>& files) {
    if (files.empty()) return false;
    size_t totalChars = 1; // 末尾双 null
    for (const auto& f : files) totalChars += f.size() + 1;

    const size_t dropBytes = sizeof(DROPFILES) + totalChars * sizeof(wchar_t);
    HGLOBAL hDrop = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, dropBytes);
    if (!hDrop) return false;
    auto* df = static_cast<DROPFILES*>(GlobalLock(hDrop));
    if (!df) {
        GlobalFree(hDrop);
        return false;
    }
    df->pFiles = sizeof(DROPFILES);
    df->fWide = TRUE;
    wchar_t* cursor = reinterpret_cast<wchar_t*>(reinterpret_cast<uint8_t*>(df) + sizeof(DROPFILES));
    for (const auto& f : files) {
        std::memcpy(cursor, f.c_str(), (f.size() + 1) * sizeof(wchar_t));
        cursor += f.size() + 1;
    }
    *cursor = L'\0';
    GlobalUnlock(hDrop);

    struct InternalBypassGuard {
        ClipboardManager* mgr;
        bool active = true;
        explicit InternalBypassGuard(ClipboardManager* m) noexcept : mgr(m) {
            mgr->beginInternalClipboardBypass();
        }
        void finishAfterClose(bool suppressFinalSeq) noexcept {
            if (!active) return;
            active = false;
            mgr->endInternalClipboardBypass(suppressFinalSeq ? GetClipboardSequenceNumber() : 0);
        }
        ~InternalBypassGuard() {
            if (active) {
                mgr->endInternalClipboardBypass(0);
            }
        }
    } bypassGuard{this};

    bool writeOk = false;
    {
        tools3000::core::ScopedClipboardSession clipSession;
        if (!clipSession.open(m_listenerHwnd, 8, 10)) {
            LOG_WARN("ClipboardManager: OpenClipboard failed when writing files (err={})", clipSession.lastError());
            GlobalFree(hDrop);
            return false;
        }
        EmptyClipboard();
        if (!SetClipboardData(CF_HDROP, hDrop)) {
            GlobalFree(hDrop);
            return false;
        }
        writeOk = true;
    } // CloseClipboard() 之后再采样最终剪贴板序列号，杜绝自重采集与 OpenClipboard 撞锁

    bypassGuard.finishAfterClose(writeOk);
    return writeOk;
}

bool ClipboardManager::writePngImageToSystemClipboard(const std::filesystem::path& pngPath) {
    std::vector<uint8_t> dibBytes;
    std::vector<uint8_t> rawPng;
    if (!decodePngFileToDibBytes(pngPath, dibBytes, rawPng)) {
        return false;
    }

    // 锁外预先构建全部剪贴板句柄（24-bit 白底 CF_DIB + GDI CF_BITMAP + PNG），
    // 确保剪贴板历史双击贴图至微信/Office 时持锁窗口 < 0.2ms。
    struct OwnedGlobal {
        HGLOBAL h = nullptr;
        ~OwnedGlobal() { if (h) GlobalFree(h); }
        HGLOBAL release() noexcept { HGLOBAL r = h; h = nullptr; return r; }
    };
    struct OwnedBitmap {
        HBITMAP h = nullptr;
        ~OwnedBitmap() { if (h) DeleteObject(h); }
        HBITMAP release() noexcept { HBITMAP r = h; h = nullptr; return r; }
    };

    OwnedGlobal preDib;
    OwnedBitmap preBmp;
    if (dibBytes.size() > sizeof(BITMAPINFOHEADER)) {
        HGLOBAL hDib = GlobalAlloc(GMEM_MOVEABLE, dibBytes.size());
        if (hDib) {
            void* p = GlobalLock(hDib);
            if (p) {
                std::memcpy(p, dibBytes.data(), dibBytes.size());
                const auto* bih = reinterpret_cast<const BITMAPINFOHEADER*>(p);
                HDC screenDc = GetDC(nullptr);
                if (screenDc) {
                    preBmp.h = CreateDIBitmap(
                        screenDc,
                        bih,
                        CBM_INIT,
                        static_cast<const uint8_t*>(p) + sizeof(BITMAPINFOHEADER),
                        reinterpret_cast<const BITMAPINFO*>(bih),
                        DIB_RGB_COLORS);
                    ReleaseDC(nullptr, screenDc);
                }
                GlobalUnlock(hDib);
                preDib.h = hDib;
            } else {
                GlobalFree(hDib);
            }
        }
    }

    OwnedGlobal prePng;
    if (m_fmtPng != 0 && !rawPng.empty()) {
        HGLOBAL hPng = GlobalAlloc(GMEM_MOVEABLE, rawPng.size());
        if (hPng) {
            void* p = GlobalLock(hPng);
            if (p) {
                std::memcpy(p, rawPng.data(), rawPng.size());
                GlobalUnlock(hPng);
                prePng.h = hPng;
            } else {
                GlobalFree(hPng);
            }
        }
    }

    if (!preDib.h && !preBmp.h && !prePng.h) {
        return false;
    }

    struct InternalBypassGuard {
        ClipboardManager* mgr;
        bool active = true;
        explicit InternalBypassGuard(ClipboardManager* m) noexcept : mgr(m) {
            mgr->beginInternalClipboardBypass();
        }
        void finishAfterClose(bool suppressFinalSeq) noexcept {
            if (!active) return;
            active = false;
            mgr->endInternalClipboardBypass(suppressFinalSeq ? GetClipboardSequenceNumber() : 0);
        }
        ~InternalBypassGuard() {
            if (active) {
                mgr->endInternalClipboardBypass(0);
            }
        }
    } bypassGuard{this};

    bool anyOk = false;
    {
        tools3000::core::ScopedClipboardSession clipSession;
        if (!clipSession.open(m_listenerHwnd, 8, 10)) {
            LOG_WARN("ClipboardManager: OpenClipboard failed when writing image (err={})", clipSession.lastError());
            return false;
        }
        EmptyClipboard();

        if (prePng.h && m_fmtPng != 0) {
            if (SetClipboardData(m_fmtPng, prePng.h)) {
                (void)prePng.release();
                anyOk = true;
            }
        }
        if (preBmp.h) {
            if (SetClipboardData(CF_BITMAP, preBmp.h)) {
                (void)preBmp.release();
                anyOk = true;
            }
        }
        if (preDib.h) {
            if (SetClipboardData(CF_DIB, preDib.h)) {
                (void)preDib.release();
                anyOk = true;
            }
        }
    } // 必须先完成 CloseClipboard() 释放系统锁与兼容格式合成，再采样最终序列号！

    bypassGuard.finishAfterClose(anyOk);
    return anyOk;
}

DWORD ClipboardManager::resolvePostFocusSettleDelayMs(std::string_view targetExe, bool sameProcess) noexcept {
    constexpr DWORD kSameProcessSettleMs = 35;
    constexpr DWORD kMultiProcessBrowserSettleMs = 65;
    constexpr DWORD kNativeAppSettleMs = 25;

    if (sameProcess) {
        return kSameProcessSettleMs;
    }

    // 提取可执行文件 basename（兼容完整路径与纯进程名，裁剪首尾空白）
    const size_t slashPos = targetExe.find_last_of("\\/");
    std::string_view base = (slashPos == std::string_view::npos)
        ? targetExe
        : targetExe.substr(slashPos + 1);
    while (!base.empty() && (base.front() == ' ' || base.front() == '\t')) {
        base.remove_prefix(1);
    }
    while (!base.empty() && (base.back() == ' ' || base.back() == '\t')) {
        base.remove_suffix(1);
    }
    if (base.empty() || base.size() > 64) {
        return kNativeAppSettleMs;
    }

    char lowerBuf[64]{};
    for (size_t i = 0; i < base.size(); ++i) {
        const unsigned char c = static_cast<unsigned char>(base[i]);
        lowerBuf[i] = (c >= 'A' && c <= 'Z') ? static_cast<char>(c - 'A' + 'a') : static_cast<char>(c);
    }
    const std::string_view lower(lowerBuf, base.size());

    // Chromium / Electron / Firefox 等多进程渲染架构在经历失焦再切回时，
    // 需通过 Browser -> Renderer IPC 恢复 <textarea>/输入框光标焦点（尤其是 Windows Server 与复杂网页弹窗）。
    static constexpr std::string_view kMultiProcessFocusSettleExes[] = {
        "chrome.exe",
        "msedge.exe",
        "brave.exe",
        "vivaldi.exe",
        "opera.exe",
        "arc.exe",
        "firefox.exe",
        "zen.exe",
        "code.exe",
        "electron.exe",
        "wechat.exe",
        "qq.exe",
        "feishu.exe",
        "dingtalk.exe",
    };
    for (const std::string_view exe : kMultiProcessFocusSettleExes) {
        if (lower == exe) {
            return kMultiProcessBrowserSettleMs;
        }
    }
    return kNativeAppSettleMs;
}

std::vector<INPUT> ClipboardManager::buildCtrlVPasteInputs(
    bool releaseAlt,
    bool releaseShift,
    bool releaseLWin,
    bool releaseRWin) {
    constexpr WORD kVkNoNameMask = 0xFCu;

    std::vector<INPUT> inputs;
    inputs.reserve(12);
    auto appendKey = [&inputs](WORD vk, DWORD flags) {
        INPUT in{};
        in.type = INPUT_KEYBOARD;
        in.ki.wVk = vk;
        in.ki.wScan = static_cast<WORD>(MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
        in.ki.dwFlags = flags;
        in.ki.dwExtraInfo = kInternalKeyboardInjectedTag;
        inputs.push_back(in);
    };

    if (releaseAlt) {
        // Issue #153 防线 2：软释放残留 VK_MENU 之前必须前置 0xFC (VK_NONAME) Down+Up 中和脉冲，
        // 彻底阻止合成的 VK_MENU KEYUP 在 Chrome/Edge 前台激活三点菜单栏并吞掉紧随其后的 Ctrl+V！
        appendKey(kVkNoNameMask, 0);
        appendKey(kVkNoNameMask, KEYEVENTF_KEYUP);
        appendKey(VK_MENU, KEYEVENTF_KEYUP);
    }
    if (releaseShift) {
        appendKey(VK_SHIFT, KEYEVENTF_KEYUP);
    }
    if (releaseLWin) {
        appendKey(VK_LWIN, KEYEVENTF_KEYUP);
    }
    if (releaseRWin) {
        appendKey(VK_RWIN, KEYEVENTF_KEYUP);
    }

    appendKey(VK_CONTROL, 0);
    appendKey('V', 0);
    appendKey('V', KEYEVENTF_KEYUP);
    appendKey(VK_CONTROL, KEYEVENTF_KEYUP);
    return inputs;
}

std::vector<uint64_t> ClipboardManager::buildBatchPromoteTouchOrder(const std::vector<uint64_t>& includedIds) {
    return std::vector<uint64_t>(includedIds.rbegin(), includedIds.rend());
}

void ClipboardManager::sendCtrlVPasteAsync(HWND targetHwnd, bool recoveredFromFocusLoss) {
    HWND resolvedTarget = nullptr;
    if (targetHwnd && IsWindow(targetHwnd)) {
        resolvedTarget = GetAncestor(targetHwnd, GA_ROOT);
        if (!resolvedTarget || !IsWindow(resolvedTarget)) {
            resolvedTarget = targetHwnd;
        }
        // 二次活体与合法性校验：杜绝向已隐藏的同进程内部覆盖层或自身剪贴板窗发送 Ctrl+V
        if (resolvedTarget && !normalizeValidTargetHwnd(resolvedTarget, nullptr)) {
            LOG_WARN("ClipboardManager: rejected stale/internal paste target hwnd=0x{:X}",
                     reinterpret_cast<uintptr_t>(resolvedTarget));
            resolvedTarget = nullptr;
        }
    }

    if (!resolvedTarget) {
        resolvedTarget = findFallbackTargetWindowBelow(GetForegroundWindow());
        if (resolvedTarget) {
            LOG_INFO("ClipboardManager: resolved fallback paste target below clipboard: exe={}",
                     queryProcessExeNameFromHwnd(resolvedTarget));
        }
    }

    DWORD targetPid = 0;
    if (resolvedTarget) {
        GetWindowThreadProcessId(resolvedTarget, &targetPid);
    }
    const bool sameProcess = (targetPid != 0 && targetPid == GetCurrentProcessId());
    const std::string targetExe = resolvedTarget ? queryProcessExeNameFromHwnd(resolvedTarget) : "";

    if (!resolvedTarget) {
        LOG_WARN("ClipboardManager: no valid visible paste target window; clipboard updated without auto Ctrl+V");
        return;
    }

    std::function<void(HWND)> restorer;
    {
        std::lock_guard<std::mutex> lock(m_notifierMutex);
        restorer = m_targetFocusRestorer;
    }

    const bool alreadyActiveAtTarget = resolvedTarget && isTargetForegroundActive(resolvedTarget);
    auto activationDone = std::make_shared<std::atomic<bool>>(alreadyActiveAtTarget);
    auto activateTarget = [resolvedTarget, sameProcess, restorer = std::move(restorer), activationDone]() {
        if (resolvedTarget && IsWindow(resolvedTarget)) {
            if (sameProcess) {
                if (IsIconic(resolvedTarget)) {
                    ShowWindow(resolvedTarget, SW_RESTORE);
                }
                if (IsWindowVisible(resolvedTarget)) {
                    BringWindowToTop(resolvedTarget);
                    SetForegroundWindow(resolvedTarget);
                    SetActiveWindow(resolvedTarget);
                    if (restorer) {
                        restorer(resolvedTarget);
                    }
                }
            } else {
                (void)tools3000::core::WinUtils::activateWindowForeground(resolvedTarget);
            }
        }
        activationDone->store(true, std::memory_order_release);
    };

    if (!alreadyActiveAtTarget) {
        auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
        if (resolvedTarget && dispatcher.isInitialized()) {
            // 使用 postDeferred 确保严格排在 ClipboardWindow::hide() 之后在拥有前台权的 UI 主线程执行
            if (!dispatcher.postDeferred(activateTarget)) {
                activationDone->store(true, std::memory_order_release);
            }
        } else {
            activateTarget();
        }
    }

    const uint64_t launchPopupEpoch = m_popupShowEpochHint.load(std::memory_order_acquire);
    const bool altDownAtLaunch = (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
    const bool shiftDownAtLaunch = (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
    const bool lwinDownAtLaunch = (GetAsyncKeyState(VK_LWIN) & 0x8000) != 0;
    const bool rwinDownAtLaunch = (GetAsyncKeyState(VK_RWIN) & 0x8000) != 0;

    std::thread([this, resolvedTarget, sameProcess, targetExe, activationDone, alreadyActiveAtTarget,
                 recoveredFromFocusLoss, launchPopupEpoch, altDownAtLaunch, shiftDownAtLaunch,
                 lwinDownAtLaunch, rwinDownAtLaunch]() {
        constexpr DWORD kPollStepMs = 10;
        constexpr DWORD kMaxDispatchWaitMs = 150;
        constexpr DWORD kMaxForegroundWaitMs = 220;
        constexpr DWORD kNoActivateSettleMs = 15;
        const DWORD postFocusSettleMs = resolvePostFocusSettleDelayMs(targetExe, sameProcess);
        DWORD actualSettleMs = kNoActivateSettleMs;

        bool targetActive = alreadyActiveAtTarget;
        if (alreadyActiveAtTarget && !recoveredFromFocusLoss) {
            // 无焦点悬浮剪贴板快车道：目标重命名框/编辑器全程未失焦，
            // 先确保双击/单击左键已完全抬起（上限 40ms），再静候 15ms 剪贴板落定即零抖动直贴！
            for (int i = 0; i < 5 && (GetAsyncKeyState(VK_LBUTTON) & 0x8000) != 0; ++i) {
                Sleep(8);
            }
            actualSettleMs = kNoActivateSettleMs;
            Sleep(actualSettleMs);
        } else if (alreadyActiveAtTarget && recoveredFromFocusLoss) {
            // 获焦态剪贴板刚由 0.1ms 本地隐藏把 Win32 前台归还目标：
            // 虽然顶层前台已瞬时到位，但 Chromium/Electron/Firefox 的 Renderer 仍需短暂回稳恢复 <textarea> 光标焦点。
            for (int i = 0; i < 5 && (GetAsyncKeyState(VK_LBUTTON) & 0x8000) != 0; ++i) {
                Sleep(8);
            }
            actualSettleMs = postFocusSettleMs;
            Sleep(actualSettleMs);
        } else {
            // 1. 等待 UI 主线程完成隐藏面板与激活目标窗口动作
            for (DWORD waited = 0; waited < kMaxDispatchWaitMs && !activationDone->load(std::memory_order_acquire);
                 waited += kPollStepMs) {
                Sleep(kPollStepMs);
            }

            // 2. 以 10ms 步进确认目标窗口已真实进入前台（最多等待 220ms）
            if (resolvedTarget && IsWindow(resolvedTarget)) {
                bool retryTried = false;
                for (DWORD waited = 0; waited < kMaxForegroundWaitMs; waited += kPollStepMs) {
                    if (isTargetForegroundActive(resolvedTarget)) {
                        targetActive = true;
                        break;
                    }
                    if (!retryTried && waited >= 80) {
                        retryTried = true;
                        AllowSetForegroundWindow(ASFW_ANY);
                        (void)tools3000::core::WinUtils::activateWindowForeground(resolvedTarget);
                    }
                    Sleep(kPollStepMs);
                }
                if (!targetActive) {
                    targetActive = isTargetForegroundActive(resolvedTarget);
                }
            }

            // 3. 前台到位后按目标进程家族留出自适应稳定缓冲（Chromium/Electron/Firefox 65ms，同进程 35ms，其余 25ms）
            actualSettleMs = postFocusSettleMs;
            Sleep(actualSettleMs);
        }

        // 安全守卫：若等待期间用户已瞬间重新呼出剪贴板，或前台依然停留在剪贴板窗自身，
        // 立刻安全中止自动注入，绝不往刚重开的新剪贴板里塞入 Ctrl+V 或弹起用户新按下的热键修饰键！
        if (m_popupShowEpochHint.load(std::memory_order_acquire) > launchPopupEpoch) {
            LOG_INFO("ClipboardManager: aborted auto Ctrl+V because clipboard reopened during settle (targetExe={})",
                     targetExe);
            return;
        }
        const HWND fgNow = GetForegroundWindow();
        if (fgNow && isClipboardPopupHwnd(fgNow)) {
            LOG_WARN("ClipboardManager: aborted auto Ctrl+V because clipboard window still holds foreground (targetExe={})",
                     targetExe);
            return;
        }

        // 4. 仅软释放「启动粘贴瞬间本来就按住且此刻仍未松开」的残留修饰键（如 Alt+1 / Shift+Enter 尚未抬手），
        //    绝不弹起用户在等待窗口期间新按下的下一轮呼出热键修饰键；同时通知 KeyboardHook 标记软释放态防状态失步。
        const bool needReleaseAlt = altDownAtLaunch && (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
        const bool needReleaseShift = shiftDownAtLaunch && (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
        const bool needReleaseLWin = lwinDownAtLaunch && (GetAsyncKeyState(VK_LWIN) & 0x8000) != 0;
        const bool needReleaseRWin = rwinDownAtLaunch && (GetAsyncKeyState(VK_RWIN) & 0x8000) != 0;

        uint8_t softReleaseMask = 0;
        if (needReleaseAlt) {
            softReleaseMask |= tools3000::core::KeyboardHook::kModMaskAlt;
        }
        if (needReleaseShift) {
            softReleaseMask |= tools3000::core::KeyboardHook::kModMaskShift;
        }
        if (needReleaseLWin || needReleaseRWin) {
            softReleaseMask |= tools3000::core::KeyboardHook::kModMaskWin;
        }
        if (softReleaseMask != 0) {
            tools3000::core::KeyboardHook::instance().notifyModifiersSoftReleased(softReleaseMask);
        }

        auto inputs = buildCtrlVPasteInputs(needReleaseAlt, needReleaseShift, needReleaseLWin, needReleaseRWin);
        const UINT sent = SendInput(static_cast<UINT>(inputs.size()), inputs.data(), sizeof(INPUT));
        LOG_INFO("ClipboardManager: dispatched auto Ctrl+V (targetExe={}, fgReady={}, recoveredFocus={}, settleMs={}, sent={}/{})",
                 targetExe, targetActive, recoveredFromFocusLoss, actualSettleMs, sent, inputs.size());
    }).detach();
}

bool ClipboardManager::activateItem(uint64_t id, bool plainTextOnly, bool autoPaste,
                                    HWND targetHwnd, bool recoveredFromFocusLoss) {
    const auto item = getItem(id);
    if (!item.is_object()) return false;

    const std::string kind = item.value("kind", "text");
    bool ok = false;

    if (kind == "image") {
        // 图片历史条目始终优先以真实位图写回剪贴板，绝不受「默认纯文本粘贴」设置降级为
        // 列表标题占位文字（如 "Image 1001x681"）；若本地图像文件丢失则直接失败返回。
        const auto blobPath = resolveImageBlobPath(id);
        std::error_code ec;
        if (!blobPath.empty() && std::filesystem::exists(blobPath, ec)) {
            ok = writePngImageToSystemClipboard(blobPath);
        }
    } else if (kind == "files" && !plainTextOnly) {
        const std::string text = item.value("text", "");
        std::vector<std::wstring> files;
        std::istringstream iss(text);
        std::string line;
        while (std::getline(iss, line)) {
            const std::string t = trimAscii(line);
            if (!t.empty()) {
                files.push_back(tools3000::core::WinUtils::utf8ToWstring(t));
            }
        }
        ok = writeFilesToSystemClipboard(files);
    } else {
        const std::string text = item.value("text", "");
        if (!text.empty()) {
            std::vector<uint8_t> htmlBytes;
            std::vector<uint8_t> rtfBytes;
            if (!plainTextOnly) {
                auto readRichFile = [&](const std::string& relName, std::vector<uint8_t>& out) {
                    const auto path = resolveSafeBlobFile(relName);
                    std::error_code ec;
                    if (path.empty() || !std::filesystem::exists(path, ec)) return;
                    const auto sz = std::filesystem::file_size(path, ec);
                    if (ec || sz == 0 || sz > kMaxRichTextBytes) return;
                    std::ifstream ifs(path, std::ios::binary);
                    if (!ifs) return;
                    out.resize(static_cast<size_t>(sz));
                    ifs.read(reinterpret_cast<char*>(out.data()), static_cast<std::streamsize>(sz));
                };
                readRichFile(item.value("htmlFile", ""), htmlBytes);
                readRichFile(item.value("rtfFile", ""), rtfBytes);
            }
            ok = writeTextToSystemClipboard(
                tools3000::core::WinUtils::utf8ToWstring(text), htmlBytes, rtfBytes);
        }
    }

    if (ok && getSettings().promoteOnPaste &&
        m_storeReady.load(std::memory_order_acquire) &&
        m_storeInitOk.load(std::memory_order_acquire)) {
        if (t3k_clip_touch_item(nullptr, id, 0) != 0) {
            notifyChanged({{"id", id}, {"touched", true}});
        }
    }

    if (ok) { tools3000::core::StatsManager::instance().recordFeatureUsage("use_clp"); if (autoPaste) sendCtrlVPasteAsync(targetHwnd, recoveredFromFocusLoss); }
    return ok;
}

bool ClipboardManager::activateItemsBatch(
    const std::vector<uint64_t>& ids,
    const std::string& separator,
    bool autoPaste,
    HWND targetHwnd,
    bool recoveredFromFocusLoss) {
    if (ids.empty()) return false;
    std::string combined;
    std::vector<uint64_t> includedIds;
    includedIds.reserve(ids.size());
    size_t added = 0;
    for (uint64_t id : ids) {
        const auto item = getItem(id);
        if (!item.is_object()) continue;
        const std::string kind = item.value("kind", "text");
        if (kind == "image") continue;
        const std::string text = item.value("text", "");
        if (text.empty()) continue;
        if (added > 0) {
            combined.append(separator);
        }
        combined.append(text);
        includedIds.push_back(id);
        ++added;
    }
    if (added == 0 || combined.empty()) return false;

    const bool ok = writeTextToSystemClipboard(tools3000::core::WinUtils::utf8ToWstring(combined));
    if (ok && getSettings().promoteOnPaste &&
        m_storeReady.load(std::memory_order_acquire) &&
        m_storeInitOk.load(std::memory_order_acquire)) {
        // Discussion #226：按逆序逐条浮顶，借助存储层单调递增 updated_ms 保证批量条目在顶部的相对顺序 100% 不变
        const auto touchOrder = buildBatchPromoteTouchOrder(includedIds);
        bool touchedAny = false;
        for (uint64_t id : touchOrder) {
            if (t3k_clip_touch_item(nullptr, id, 0) != 0) {
                touchedAny = true;
            }
        }
        if (touchedAny) {
            notifyChanged({{"batchTouched", true}});
        }
    }
    if (ok) { tools3000::core::StatsManager::instance().recordFeatureUsage("use_clp"); if (autoPaste) sendCtrlVPasteAsync(targetHwnd, recoveredFromFocusLoss); }
    return ok;
}

// ─────────────────────────────────────────────────────────────────────────────
// 粘贴队列（顺序接力粘贴 / Paste Queue）统一执行与串行防竞态投递管线
// ─────────────────────────────────────────────────────────────────────────────

void ClipboardManager::setPasteQueueObserver(std::function<void(const PasteQueueSnapshot&)> observer) {
    {
        std::lock_guard<std::mutex> lock(m_pasteQueueObserverMutex);
        m_pasteQueueObserver = std::move(observer);
    }
    handlePasteQueueSnapshotChanged(m_pasteQueue.snapshot());
}

void ClipboardManager::handlePasteQueueSnapshotChanged(const PasteQueueSnapshot& snap) {
    if (!snap.hasPending()) {
        m_hijackedCtrlVDown.store(false, std::memory_order_release);
    }
    if (!snap.active) {
        m_hijackedEscDown.store(false, std::memory_order_release);
    }

    const auto payload = PasteQueueEngine::snapshotToJson(snap);
    tools3000::core::MessageBridge::instance().pushEvent("clipboard:queueChanged", payload);

    std::function<void(const std::string&)> webCb;
    {
        std::lock_guard<std::mutex> lock(m_notifierMutex);
        webCb = m_changeNotifier;
    }
    if (webCb) {
        const std::string envelope =
            R"({"type":"event","event":"clipboard:queueChanged","data":)" + payload.dump() + "}";
        tools3000::core::MainThreadDispatcher::instance().post([webCb = std::move(webCb), envelope]() {
            webCb(envelope);
        });
    }

    std::function<void(const PasteQueueSnapshot&)> obs;
    {
        std::lock_guard<std::mutex> lock(m_pasteQueueObserverMutex);
        obs = m_pasteQueueObserver;
    }
    if (obs) {
        obs(snap);
    }
}

nlohmann::json ClipboardManager::getPasteQueueStateJson() const {
    return m_pasteQueue.toJson();
}

PasteQueueSnapshot ClipboardManager::getPasteQueueSnapshot() const {
    return m_pasteQueue.snapshot();
}

size_t ClipboardManager::enqueueClipboardIds(const std::vector<uint64_t>& ids, bool append) {
    if (ids.empty()) return 0;
    std::vector<PasteQueueItem> batch;
    batch.reserve((std::min)(ids.size(), PasteQueueEngine::kMaxQueueItems));

    for (uint64_t id : ids) {
        if (batch.size() >= PasteQueueEngine::kMaxQueueItems) break;
        const auto item = getItem(id);
        if (!item.is_object()) continue;
        PasteQueueItem qi{};
        qi.historyId = id;
        qi.kind = item.value("kind", "text");
        qi.preview = item.value("preview", "");
        if (qi.preview.empty()) {
            qi.preview = item.value("text", "");
        }
        qi.colorHex = item.value("colorHex", "");
        qi.imageWidth = item.value("imageWidth", 0u);
        qi.imageHeight = item.value("imageHeight", 0u);
        batch.push_back(std::move(qi));
    }

    if (!append) {
        m_autoFillGeneration.fetch_add(1, std::memory_order_acq_rel);
    }
    const size_t added = m_pasteQueue.enqueueItems(std::move(batch), append);
    LOG_INFO("PasteQueue: enqueued {} clipboard items (append={})", added, append);
    return added;
}

size_t ClipboardManager::enqueueSplitLines(const std::string& rawTextUtf8, bool append) {
    if (!append) {
        m_autoFillGeneration.fetch_add(1, std::memory_order_acq_rel);
    }
    const size_t added = m_pasteQueue.enqueueSplitLines(rawTextUtf8, append);
    LOG_INFO("PasteQueue: enqueued {} split lines (append={})", added, append);
    return added;
}

bool ClipboardManager::togglePasteQueueRecording() {
    syncSystemClipboardIfNeeded();
    const bool nowRecording = m_pasteQueue.toggleRecording();
    LOG_INFO("PasteQueue: recording toggled (recording={})", nowRecording);
    return nowRecording;
}

void ClipboardManager::stopPasteQueueRecording() {
    m_pasteQueue.stopRecording();
}

bool ClipboardManager::writeQueueItemToSystemClipboard(const PasteQueueItem& item, bool plainTextOnly) {
    if (item.isInlineText()) {
        if (item.inlineText.empty()) return false;
        return writeTextToSystemClipboard(tools3000::core::WinUtils::utf8ToWstring(item.inlineText));
    }
    return activateItem(item.historyId, plainTextOnly, false, nullptr);
}

bool ClipboardManager::sendSynthesizedComboToTarget(
    HWND targetHwnd,
    WORD keyVk,
    bool withCtrl,
    bool suppressAltMenu) {
    HWND resolvedTarget = nullptr;
    if (targetHwnd && IsWindow(targetHwnd)) {
        resolvedTarget = normalizeValidTargetHwnd(targetHwnd, nullptr);
    }
    if (!resolvedTarget) {
        resolvedTarget = normalizeValidTargetHwnd(GetForegroundWindow(), nullptr);
    }
    if (!resolvedTarget) {
        resolvedTarget = findFallbackTargetWindowBelow(GetForegroundWindow());
    }
    if (!resolvedTarget) {
        LOG_WARN("PasteQueue: no valid target window for synthesized key vk=0x{:X}", keyVk);
        return false;
    }

    if (!isTargetForegroundActive(resolvedTarget)) {
        (void)tools3000::core::WinUtils::activateWindowForeground(resolvedTarget);
        for (int i = 0; i < 15 && !isTargetForegroundActive(resolvedTarget); ++i) {
            Sleep(10);
        }
        Sleep(18);
    }

    const HWND fgNow = GetForegroundWindow();
    wchar_t fgCls[64]{};
    const bool isOverlayFg = fgNow && (
        isClipboardPopupHwnd(fgNow) ||
        (GetClassNameW(fgNow, fgCls, static_cast<int>(std::size(fgCls))) > 0 &&
         std::wstring_view(fgCls) == L"Tools3000_PasteQueueOverlay"));
    if (isOverlayFg) {
        LOG_WARN("PasteQueue: aborted keystroke because internal overlay holds foreground");
        return false;
    }

    std::vector<INPUT> inputs;
    inputs.reserve(14);
    auto pushKey = [&inputs](WORD vk, DWORD flags) {
        INPUT in{};
        in.type = INPUT_KEYBOARD;
        in.ki.wVk = vk;
        in.ki.wScan = static_cast<WORD>(MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
        in.ki.dwFlags = flags;
        in.ki.dwExtraInfo = kPasteQueueInjectedTag;
        inputs.push_back(in);
    };

    const bool altDown = (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
    const bool shiftDown = (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
    const bool lwinDown = (GetAsyncKeyState(VK_LWIN) & 0x8000) != 0;
    const bool rwinDown = (GetAsyncKeyState(VK_RWIN) & 0x8000) != 0;
    const bool ctrlAlreadyDown = (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0;

    // 物理修饰键真态保活：即将被我们 SendInput 软弹起的修饰键提前通知 KeyboardHook，
    // 确保用户手指按住 Alt/Shift/Win 不放连敲主键（如按住 Alt 连敲 Q）时，后续按键 100% 命中热键连射而不漏出裸字母。
    uint8_t softReleasedMods = 0;
    if (altDown) softReleasedMods |= tools3000::core::KeyboardHook::kModMaskAlt;
    if (shiftDown) softReleasedMods |= tools3000::core::KeyboardHook::kModMaskShift;
    if (lwinDown || rwinDown) softReleasedMods |= tools3000::core::KeyboardHook::kModMaskWin;
    if (!withCtrl && ctrlAlreadyDown) softReleasedMods |= tools3000::core::KeyboardHook::kModMaskCtrl;
    if (softReleasedMods != 0) {
        tools3000::core::KeyboardHook::instance().notifyModifiersSoftReleased(softReleasedMods);
    }

    if (altDown) {
        if (suppressAltMenu) {
            // 注入无害 VK_NONAME 脉冲中和 Alt 菜单栏激活，彻底杜绝 Alt+Q 粘贴时菜单抢走焦点
            pushKey(VK_NONAME, 0);
            pushKey(VK_NONAME, KEYEVENTF_KEYUP);
        }
        pushKey(VK_MENU, KEYEVENTF_KEYUP);
    }
    if (shiftDown) pushKey(VK_SHIFT, KEYEVENTF_KEYUP);
    if (lwinDown) pushKey(VK_LWIN, KEYEVENTF_KEYUP);
    if (rwinDown) pushKey(VK_RWIN, KEYEVENTF_KEYUP);

    if (withCtrl) {
        // 关键极客细节：若用户在「接管 Ctrl+V」模式下一直按住物理 Ctrl 连敲 V，
        // 绝不额外补发 Ctrl KEYUP 破坏用户物理按住状态，仅发送 V 脉冲实现丝滑连射！
        if (!ctrlAlreadyDown) {
            pushKey(VK_CONTROL, 0);
        }
        pushKey(keyVk, 0);
        pushKey(keyVk, KEYEVENTF_KEYUP);
        if (!ctrlAlreadyDown) {
            pushKey(VK_CONTROL, KEYEVENTF_KEYUP);
        }
    } else {
        if (ctrlAlreadyDown) {
            pushKey(VK_CONTROL, KEYEVENTF_KEYUP);
        }
        pushKey(keyVk, 0);
        pushKey(keyVk, KEYEVENTF_KEYUP);
    }

    const UINT sent = SendInput(static_cast<UINT>(inputs.size()), inputs.data(), sizeof(INPUT));
    return sent == inputs.size();
}

void ClipboardManager::ensureQueueDeliveryWorkerLocked() {
    if (!m_queueDeliveryWorker.joinable()) {
        m_queueDeliveryWorker = std::jthread([this](std::stop_token st) {
            queueDeliveryLoop(st);
        });
    }
}

void ClipboardManager::queueDeliveryLoop(std::stop_token st) {
    while (!st.stop_requested()) {
        QueueDeliveryTask task{};
        {
            std::unique_lock<std::mutex> lock(m_queueDeliveryMutex);
            m_queueDeliveryCv.wait(lock, st, [this]() { return !m_queueDeliveryTasks.empty(); });
            if (st.stop_requested()) break;
            task = std::move(m_queueDeliveryTasks.front());
            m_queueDeliveryTasks.pop_front();
        }

        if (task.kind == QueueDeliveryTask::Kind::SinglePaste) {
            if (!writeQueueItemToSystemClipboard(task.item, task.plainTextOnly)) {
                LOG_WARN("PasteQueue: failed to write queued item to clipboard (historyId={})", task.item.historyId);
                continue;
            }
            // 短暂让位等待剪贴板状态落定，随后同步发键并保留 60ms 目标软件消费窗口，杜绝连按覆盖竞态
            Sleep(15);
            (void)sendSynthesizedComboToTarget(task.targetHwnd, 'V', true, true);
            Sleep(60);
        } else if (task.kind == QueueDeliveryTask::Kind::AutoFillTab) {
            constexpr size_t kMaxAutoFillSteps = 50;
            const int delayMs = std::clamp(task.tabDelayMs, 25, 500);
            m_pasteQueue.setAutoFilling(true);

            size_t pastedSteps = 0;
            while (!st.stop_requested() &&
                   m_autoFillGeneration.load(std::memory_order_acquire) == task.generation &&
                   pastedSteps < kMaxAutoFillSteps) {
                bool completedQueue = false;
                auto nextItem = m_pasteQueue.consumeNext(&completedQueue);
                if (!nextItem.has_value()) {
                    break;
                }
                if (!writeQueueItemToSystemClipboard(*nextItem, task.plainTextOnly)) {
                    LOG_WARN("PasteQueue AutoFill: skipped item due to clipboard write failure");
                    break;
                }
                Sleep(15);
                if (!sendSynthesizedComboToTarget(task.targetHwnd, 'V', true, true)) {
                    break;
                }
                ++pastedSteps;
                Sleep(static_cast<DWORD>(delayMs));

                if (completedQueue ||
                    st.stop_requested() ||
                    m_autoFillGeneration.load(std::memory_order_acquire) != task.generation ||
                    !m_pasteQueue.hasPendingFast()) {
                    break;
                }

                // 切到下一个表单输入框：发送纯 Tab 并留出焦点迁移缓冲
                (void)sendSynthesizedComboToTarget(task.targetHwnd, VK_TAB, false, true);
                Sleep(35);
            }

            m_pasteQueue.setAutoFilling(false);
            LOG_INFO("PasteQueue AutoFill: finished (steps={})", pastedSteps);
        }
    }
}

bool ClipboardManager::pasteNextFromQueue(
    HWND targetHwnd,
    bool overridePlainText,
    bool usePlainTextOverride) {
    if (!m_enabled.load(std::memory_order_acquire)) return false;

    bool completedQueue = false;
    auto nextItem = m_pasteQueue.consumeNext(&completedQueue);
    if (!nextItem.has_value()) {
        return false;
    }

    const auto s = getSettings();
    const bool plainText = usePlainTextOverride ? overridePlainText : s.plainTextByDefault;

    QueueDeliveryTask task{};
    task.kind = QueueDeliveryTask::Kind::SinglePaste;
    task.item = std::move(*nextItem);
    task.plainTextOnly = plainText;
    task.targetHwnd = targetHwnd;

    {
        std::lock_guard<std::mutex> lock(m_queueDeliveryMutex);
        ensureQueueDeliveryWorkerLocked();
        m_queueDeliveryTasks.push_back(std::move(task));
    }
    m_queueDeliveryCv.notify_one();

    if (completedQueue) {
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trW(L"粘贴队列已全部贴完", L"Paste queue completed")
        });
    }
    return true;
}

bool ClipboardManager::skipNextInQueue() {
    return m_pasteQueue.skipNext(nullptr);
}

bool ClipboardManager::stepBackInQueue() {
    return m_pasteQueue.stepBack();
}

bool ClipboardManager::jumpToInQueue(size_t index) {
    return m_pasteQueue.jumpTo(index);
}

bool ClipboardManager::removeFromQueue(uint64_t queueItemId) {
    return m_pasteQueue.removeByQueueItemId(queueItemId);
}

bool ClipboardManager::moveItemInQueue(size_t fromIndex, size_t toIndex) {
    return m_pasteQueue.moveItem(fromIndex, toIndex);
}

void ClipboardManager::setPasteQueueLoopMode(bool loop) {
    m_pasteQueue.setLoopMode(loop);
}

bool ClipboardManager::startPasteQueueAutoFillTab(HWND targetHwnd) {
    if (!m_enabled.load(std::memory_order_acquire) || !m_pasteQueue.hasPendingFast()) {
        return false;
    }
    const uint64_t gen = m_autoFillGeneration.fetch_add(1, std::memory_order_acq_rel) + 1;
    const auto s = getSettings();

    QueueDeliveryTask task{};
    task.kind = QueueDeliveryTask::Kind::AutoFillTab;
    task.plainTextOnly = s.plainTextByDefault;
    task.targetHwnd = targetHwnd;
    task.generation = gen;
    task.tabDelayMs = s.pasteQueueTabDelayMs;

    {
        std::lock_guard<std::mutex> lock(m_queueDeliveryMutex);
        ensureQueueDeliveryWorkerLocked();
        m_queueDeliveryTasks.clear();
        m_queueDeliveryTasks.push_back(std::move(task));
    }
    m_queueDeliveryCv.notify_one();
    LOG_INFO("PasteQueue: started Auto-Tab fill (gen={}, tabDelayMs={})", gen, s.pasteQueueTabDelayMs);
    return true;
}

void ClipboardManager::stopPasteQueueAutoFill() {
    m_autoFillGeneration.fetch_add(1, std::memory_order_acq_rel);
    m_pasteQueue.setAutoFilling(false);
}

void ClipboardManager::clearPasteQueue() {
    m_autoFillGeneration.fetch_add(1, std::memory_order_acq_rel);
    {
        std::lock_guard<std::mutex> lock(m_queueDeliveryMutex);
        m_queueDeliveryTasks.clear();
    }
    m_pasteQueue.clear();
    LOG_INFO("PasteQueue: cleared");
}

bool ClipboardManager::handlePasteQueueLowLevelKey(const KBDLLHOOKSTRUCT& data, WPARAM wParam) noexcept {
    // 绝不拦截自身或外部模拟注入按键，100% 免疫自触发死循环
    if ((data.flags & LLKHF_INJECTED) != 0 || data.dwExtraInfo == kPasteQueueInjectedTag) {
        return false;
    }
    // 1ns 原子快路径：队列未激活时零开销直接短路
    if (!m_pasteQueue.isActiveFast()) {
        return false;
    }

    const bool isDown = (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN);
    const bool isUp = (wParam == WM_KEYUP || wParam == WM_SYSKEYUP);
    if (!isDown && !isUp) {
        return false;
    }

    // 1. Auto-Tab 自动连填期间按 Esc 毫秒急停
    if (data.vkCode == VK_ESCAPE && m_pasteQueue.isAutoFillingFast()) {
        if (isDown) {
            m_hijackedEscDown.store(true, std::memory_order_release);
            m_autoFillGeneration.fetch_add(1, std::memory_order_acq_rel);
            tools3000::core::MainThreadDispatcher::instance().post([this]() {
                stopPasteQueueAutoFill();
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::trW(L"已停止自动连填", L"Auto-Tab fill stopped")
                });
            });
            return true;
        }
        if (isUp && m_hijackedEscDown.exchange(false, std::memory_order_acq_rel)) {
            return true;
        }
        return false;
    }

    // 2. 仅当用户主动开启「队列激活期间接管 Ctrl+V」且队列尚有待贴条目时才介入
    if (!m_pasteQueueHijackCtrlVFast.load(std::memory_order_acquire) || !m_pasteQueue.hasPendingFast()) {
        return false;
    }

    // 放行剪贴板悬浮面板自身（含 WebView2 与 Slint 原生窗口）获焦期间的原生按键操作
    const HWND fg = GetForegroundWindow();
    if (fg && isClipboardPopupHwnd(fg)) {
        return false;
    }

    const bool ctrlDown = (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0;
    const bool altDown = (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
    const bool shiftDown = (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
    const bool winDown = ((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) ||
                         ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0);

    // 2a. 接管态下按无修饰 Esc：立刻解散队列并恢复普通 Ctrl+V
    if (data.vkCode == VK_ESCAPE && !ctrlDown && !altDown && !shiftDown && !winDown) {
        if (isDown) {
            m_hijackedEscDown.store(true, std::memory_order_release);
            tools3000::core::MainThreadDispatcher::instance().post([this]() {
                clearPasteQueue();
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::trW(L"已退出粘贴队列，恢复普通粘贴", L"Paste queue cleared; normal Ctrl+V restored")
                });
            });
            return true;
        }
        if (isUp && m_hijackedEscDown.exchange(false, std::memory_order_acq_rel)) {
            return true;
        }
        return false;
    }

    // 2b. 接管态下按纯 Ctrl+V：逐条消费粘贴队列
    if (data.vkCode == 'V') {
        if (isDown && ctrlDown && !altDown && !shiftDown && !winDown) {
            m_hijackedCtrlVDown.store(true, std::memory_order_release);
            const HWND targetHwnd = fg;
            tools3000::core::MainThreadDispatcher::instance().post([this, targetHwnd]() {
                (void)pasteNextFromQueue(targetHwnd);
            });
            return true;
        }
        if (isUp && m_hijackedCtrlVDown.exchange(false, std::memory_order_acq_rel)) {
            return true;
        }
    }

    return false;
}

bool ClipboardManager::exportClipboardBackupJson(
    const tools3000::core::backup::BackupScope& rawScope,
    nlohmann::json& outJson,
    std::string& outError) const {
    outJson = nlohmann::json::object();
    outError.clear();

    if (!m_initialized.load(std::memory_order_acquire)) {
        outError = "clipboard_not_initialized";
        return false;
    }
    if (!waitForStoreReady(3000u)) {
        outError = "clipboard_store_not_ready";
        return false;
    }

    const auto scope = tools3000::core::backup::ConfigBackupService::sanitizeScope(rawScope);
    const uint64_t maxImageBytes = static_cast<uint64_t>(scope.clipboardMaxImageKb) * 1024ull;
    const uint64_t maxTotalImageBytes = static_cast<uint64_t>(scope.clipboardMaxTotalImageMb) * 1024ull * 1024ull;

    char* raw = t3k_clipboard_export_filtered_json(
        scope.clipboardText ? 1 : 0,
        scope.clipboardColor ? 1 : 0,
        scope.clipboardImage ? 1 : 0,
        scope.clipboardFile ? 1 : 0,
        maxImageBytes,
        maxTotalImageBytes,
        static_cast<uint32_t>(scope.clipboardMaxItems));
    if (!raw) {
        outError = "clipboard_export_failed";
        return false;
    }

    std::string rawJson(raw);
    t3k_clipboard_free_string(raw);
    try {
        outJson = nlohmann::json::parse(rawJson);
    } catch (...) {
        outJson = nlohmann::json::object();
        outError = "clipboard_export_invalid_json";
        return false;
    }
    if (!outJson.is_object()) {
        outJson = nlohmann::json::object();
        outError = "clipboard_export_invalid_json";
        return false;
    }
    return true;
}

bool ClipboardManager::importClipboardBackupJson(
    const tools3000::core::backup::BackupScope& rawScope,
    const nlohmann::json& payloadJson,
    int& outImportedCount,
    std::string& outError) {
    outImportedCount = 0;
    outError.clear();

    if (!m_initialized.load(std::memory_order_acquire)) {
        outError = "clipboard_not_initialized";
        return false;
    }
    if (!waitForStoreReady(3000u)) {
        outError = "clipboard_store_not_ready";
        return false;
    }
    if (!payloadJson.is_object()) {
        outError = "invalid_clipboard_payload";
        return false;
    }

    const auto scope = tools3000::core::backup::ConfigBackupService::sanitizeScope(rawScope);
    const std::string serialized = payloadJson.dump();
    char* errRaw = nullptr;
    const int32_t imported = t3k_clipboard_import_filtered_json(
        serialized.c_str(),
        scope.clipboardText ? 1 : 0,
        scope.clipboardColor ? 1 : 0,
        scope.clipboardImage ? 1 : 0,
        scope.clipboardFile ? 1 : 0,
        &errRaw);

    if (errRaw) {
        outError.assign(errRaw);
        t3k_clipboard_free_string(errRaw);
    }
    if (imported < 0) {
        if (outError.empty()) {
            outError = "clipboard_import_failed";
        }
        return false;
    }

    outImportedCount = static_cast<int>(imported);
    if (outImportedCount > 0) {
        notifyChanged({
            {"reason", "backup_restored"},
            {"importedCount", outImportedCount},
        });
    }
    return true;
}

}  // namespace tools3000::clipboard
