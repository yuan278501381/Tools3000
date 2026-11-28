// ─────────────────────────────────────────────────────────────────────────────
// ClipboardManager.cpp — 原生 Win32 事件驱动剪贴板监听与 Rust 持久化内核集成
// ─────────────────────────────────────────────────────────────────────────────

#include "clipboard/ClipboardManager.h"
#include "clipboard/ClipboardRustFfi.h"

extern "C" char* t3k_clip_query_json_v2(
    const char* query_utf8,
    const char* filter_kind_utf8,
    const char* group_id_utf8,
    uint32_t limit,
    uint32_t offset,
    int32_t exclude_pinned);

#include "core/config/ConfigManager.h"
#include "core/events/MainThreadDispatcher.h"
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
    const DWORD attrs = GetFileAttributesW(exePath.c_str());
    if (attrs == INVALID_FILE_ATTRIBUTES || (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0) {
        return;
    }

    DWORD dummyHandle = 0;
    const DWORD infoSize = GetFileVersionInfoSizeW(exePath.c_str(), &dummyHandle);
    if (infoSize == 0 || infoSize > 4u * 1024u * 1024u) {
        return;
    }

    std::vector<BYTE> buffer(infoSize);
    if (!GetFileVersionInfoW(exePath.c_str(), 0, infoSize, buffer.data())) {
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
    const DWORD attrs = GetFileAttributesW(path.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0;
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

/// 使用 WIC 将本地 PNG 文件解码为 32bpp BGRA DIB 字节块，供无损写回剪贴板 CF_DIB
bool decodePngFileToDibBytes(
    const std::filesystem::path& pngPath,
    std::vector<uint8_t>& outDib,
    std::vector<uint8_t>& outRawPng) {
    outDib.clear();
    outRawPng.clear();

    std::ifstream ifs(pngPath, std::ios::binary);
    if (!ifs) return false;
    outRawPng.assign(std::istreambuf_iterator<char>(ifs), std::istreambuf_iterator<char>());
    if (outRawPng.empty()) return false;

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
    if (FAILED(stream->InitializeFromMemory(outRawPng.data(), static_cast<DWORD>(outRawPng.size())))) return false;

    ComPtr<IWICBitmapDecoder> decoder;
    if (FAILED(factory->CreateDecoderFromStream(
            stream.Get(), nullptr, WICDecodeMetadataCacheOnDemand, decoder.GetAddressOf()))) {
        return false;
    }
    ComPtr<IWICBitmapFrameDecode> frame;
    if (FAILED(decoder->GetFrame(0, frame.GetAddressOf()))) return false;

    UINT w = 0, h = 0;
    if (FAILED(frame->GetSize(&w, &h)) || w == 0 || h == 0) return false;

    ComPtr<IWICFormatConverter> conv;
    if (FAILED(factory->CreateFormatConverter(conv.GetAddressOf()))) return false;
    if (FAILED(conv->Initialize(
            frame.Get(), GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone,
            nullptr, 0.0, WICBitmapPaletteTypeCustom))) {
        return false;
    }

    const size_t stride = static_cast<size_t>(w) * 4u;
    const size_t pixelBytes = stride * static_cast<size_t>(h);
    std::vector<uint8_t> topDown(pixelBytes);
    if (FAILED(conv->CopyPixels(nullptr, static_cast<UINT>(stride), static_cast<UINT>(pixelBytes), topDown.data()))) {
        return false;
    }

    // CF_DIB 兼容标准正高度 (bottom-up) 像素排列，通吃所有 Win32/Office/微信应用
    BITMAPINFOHEADER bih{};
    bih.biSize = sizeof(BITMAPINFOHEADER);
    bih.biWidth = static_cast<LONG>(w);
    bih.biHeight = static_cast<LONG>(h);
    bih.biPlanes = 1;
    bih.biBitCount = 32;
    bih.biCompression = BI_RGB;
    bih.biSizeImage = static_cast<DWORD>(pixelBytes);

    outDib.resize(sizeof(BITMAPINFOHEADER) + pixelBytes);
    std::memcpy(outDib.data(), &bih, sizeof(BITMAPINFOHEADER));
    uint8_t* dst = outDib.data() + sizeof(BITMAPINFOHEADER);
    for (UINT y = 0; y < h; ++y) {
        const uint8_t* srcRow = topDown.data() + static_cast<size_t>(h - 1 - y) * stride;
        std::memcpy(dst + static_cast<size_t>(y) * stride, srcRow, stride);
    }
    return true;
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

bool ClipboardManager::initialize(HINSTANCE hInstance, const std::filesystem::path& customDataDir) {
    if (m_initialized.load(std::memory_order_acquire)) {
        return true;
    }

    // 1. 加载单一事实源配置
    auto& cfg = tools3000::core::ConfigManager::instance();
    ClipboardSettings loaded{};
    loaded.enabled = cfg.has("/plugins/clipboard/enabled")
        ? cfg.get<bool>("/plugins/clipboard/enabled", true)
        : cfg.get<bool>("/clipboard/enabled", true);
    loaded.hotkey = cfg.get<std::string>("/hotkeys/Toggle Clipboard", "Alt+V");
    loaded.maxItems = std::clamp(cfg.get<int>("/clipboard/maxItems", 500), 20, 5000);
    loaded.maxDays = std::clamp(cfg.get<int>("/clipboard/maxDays", 30), 0, 3650);
    loaded.maxImageMb = std::clamp(cfg.get<int>("/clipboard/maxImageMb", 16), 1, 64);
    loaded.autoPaste = cfg.get<bool>("/clipboard/autoPaste", true);
    loaded.plainTextByDefault = cfg.get<bool>("/clipboard/plainTextByDefault", false);
    loaded.captureImages = cfg.get<bool>("/clipboard/captureImages", true);
    loaded.captureFiles = cfg.get<bool>("/clipboard/captureFiles", true);
    loaded.hidePinnedInOtherCategories = cfg.get<bool>("/clipboard/hidePinnedInOtherCategories", false);
    loaded.hideOnBlur = cfg.get<bool>("/clipboard/hideOnBlur", true);
    loaded.hideOnPaste = cfg.get<bool>("/clipboard/hideOnPaste", true);
    loaded.keepOpenAfterDrag = cfg.get<bool>("/clipboard/keepOpenAfterDrag", true);
    loaded.singleClickPaste = cfg.get<bool>("/clipboard/singleClickPaste", false);
    loaded.windowPositionMode = cfg.get<std::string>("/clipboard/windowPositionMode", "follow_mouse");
    if (loaded.windowPositionMode != "follow_mouse" &&
        loaded.windowPositionMode != "remember_last" &&
        loaded.windowPositionMode != "fixed") {
        loaded.windowPositionMode = "follow_mouse";
    }
    loaded.windowWidthDip = std::clamp(cfg.get<int>("/clipboard/windowWidthDip", 760), 560, 2400);
    loaded.windowHeightDip = std::clamp(cfg.get<int>("/clipboard/windowHeightDip", 560), 420, 1600);
    loaded.hasFixedAnchor = cfg.get<bool>("/clipboard/hasFixedAnchor", false);
    loaded.fixedX = cfg.get<int>("/clipboard/fixedX", 0);
    loaded.fixedY = cfg.get<int>("/clipboard/fixedY", 0);
    loaded.fixedRelX = std::clamp(cfg.get<double>("/clipboard/fixedRelX", 0.5), 0.0, 1.0);
    loaded.fixedRelY = std::clamp(cfg.get<double>("/clipboard/fixedRelY", 0.38), 0.0, 1.0);
    loaded.fixedMonitorDevice = cfg.get<std::string>("/clipboard/fixedMonitorDevice", "");
    loaded.lockWindowBounds = cfg.get<bool>("/clipboard/lockWindowBounds", false);
    loaded.excludedApps = cfg.get<std::string>(
        "/clipboard/excludedApps", loaded.excludedApps);

    {
        std::lock_guard<std::mutex> lock(m_settingsMutex);
        m_settings = loaded;
        m_dataDir = customDataDir.empty() ? resolveDefaultClipboardDataDir() : customDataDir;
        m_blobsDir = m_dataDir / L"blobs";
    }

    std::error_code ec;
    std::filesystem::create_directories(m_blobsDir, ec);

    // 2. 启动 Rust 持久化存储内核并加载来源应用元信息缓存
    const std::string dataDirUtf8 = tools3000::core::WinUtils::wstringToUtf8(m_dataDir.wstring());
    if (t3k_clip_init(dataDirUtf8.c_str()) == 0) {
        LOG_ERROR("ClipboardManager: Rust persistent store init failed for {}", dataDirUtf8);
        return false;
    }
    {
        std::lock_guard<std::mutex> lock(m_appMetaMutex);
        loadAppMetadataCacheLocked();
    }

    // 3. 注册 Windows 标准隐私、图片与富文本 (HTML/RTF) 剪贴板格式
    m_fmtExcludeMonitor = RegisterClipboardFormatW(L"ExcludeClipboardContentFromMonitorProcessing");
    m_fmtCanIncludeHistory = RegisterClipboardFormatW(L"CanIncludeInClipboardHistory");
    m_fmtViewerIgnore = RegisterClipboardFormatW(L"Clipboard Viewer Ignore");
    m_fmtPng = RegisterClipboardFormatW(L"PNG");
    m_fmtHtml = RegisterClipboardFormatW(L"HTML Format");
    m_fmtRtf = RegisterClipboardFormatW(L"Rich Text Format");
    m_lastProcessedSeq = GetClipboardSequenceNumber();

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

    LOG_INFO("ClipboardManager: initialized (enabled={}, dataDir={})", loaded.enabled, dataDirUtf8);
    return true;
}

void ClipboardManager::shutdown() {
    if (!m_initialized.exchange(false, std::memory_order_acq_rel)) {
        return;
    }
    m_enabled.store(false, std::memory_order_release);
    ensureListenerRegistered(false);

    if (m_listenerHwnd) {
        KillTimer(m_listenerHwnd, IDT_CLIP_DEBOUNCE);
        DestroyWindow(m_listenerHwnd);
        m_listenerHwnd = nullptr;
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

    t3k_clip_shutdown();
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

ClipboardSettings ClipboardManager::getSettings() const {
    std::lock_guard<std::mutex> lock(m_settingsMutex);
    return m_settings;
}

bool ClipboardManager::updateSettings(const ClipboardSettings& next) {
    ClipboardSettings clamped = next;
    clamped.maxItems = std::clamp(clamped.maxItems, 20, 5000);
    clamped.maxDays = std::clamp(clamped.maxDays, 0, 3650);
    clamped.maxImageMb = std::clamp(clamped.maxImageMb, 1, 64);
    if (clamped.windowPositionMode != "follow_mouse" &&
        clamped.windowPositionMode != "remember_last" &&
        clamped.windowPositionMode != "fixed") {
        clamped.windowPositionMode = "follow_mouse";
    }
    clamped.windowWidthDip = std::clamp(clamped.windowWidthDip, 560, 2400);
    clamped.windowHeightDip = std::clamp(clamped.windowHeightDip, 420, 1600);
    clamped.fixedRelX = std::clamp(clamped.fixedRelX, 0.0, 1.0);
    clamped.fixedRelY = std::clamp(clamped.fixedRelY, 0.0, 1.0);

    {
        std::lock_guard<std::mutex> lock(m_settingsMutex);
        m_settings = clamped;
    }
    m_enabled.store(clamped.enabled, std::memory_order_release);

    auto& cfg = tools3000::core::ConfigManager::instance();
    const bool saved = cfg.mergePatch({
        {"clipboard", {
            {"enabled", clamped.enabled},
            {"maxItems", clamped.maxItems},
            {"maxDays", clamped.maxDays},
            {"maxImageMb", clamped.maxImageMb},
            {"autoPaste", clamped.autoPaste},
            {"plainTextByDefault", clamped.plainTextByDefault},
            {"captureImages", clamped.captureImages},
            {"captureFiles", clamped.captureFiles},
            {"hidePinnedInOtherCategories", clamped.hidePinnedInOtherCategories},
            {"hideOnBlur", clamped.hideOnBlur},
            {"hideOnPaste", clamped.hideOnPaste},
            {"keepOpenAfterDrag", clamped.keepOpenAfterDrag},
            {"singleClickPaste", clamped.singleClickPaste},
            {"windowPositionMode", clamped.windowPositionMode},
            {"windowWidthDip", clamped.windowWidthDip},
            {"windowHeightDip", clamped.windowHeightDip},
            {"hasFixedAnchor", clamped.hasFixedAnchor},
            {"fixedX", clamped.fixedX},
            {"fixedY", clamped.fixedY},
            {"fixedRelX", clamped.fixedRelX},
            {"fixedRelY", clamped.fixedRelY},
            {"fixedMonitorDevice", clamped.fixedMonitorDevice},
            {"lockWindowBounds", clamped.lockWindowBounds},
            {"excludedApps", clamped.excludedApps}
        }},
        {"plugins", {
            {"clipboard", {{"enabled", clamped.enabled}}}
        }}
    }, "/clipboard");

    tools3000::core::MainThreadDispatcher::instance().post([this, en = clamped.enabled]() {
        ensureListenerRegistered(en);
    });

    if (m_initialized.load(std::memory_order_acquire)) {
        (void)t3k_clip_prune(static_cast<uint32_t>(clamped.maxItems), static_cast<uint32_t>(clamped.maxDays));
    }
    tools3000::core::MessageBridge::instance().pushEvent(
        "clipboard:settingsChanged",
        {
            {"autoPaste", clamped.autoPaste},
            {"plainTextByDefault", clamped.plainTextByDefault},
            {"hidePinnedInOtherCategories", clamped.hidePinnedInOtherCategories},
            {"hideOnBlur", clamped.hideOnBlur},
            {"hideOnPaste", clamped.hideOnPaste},
            {"keepOpenAfterDrag", clamped.keepOpenAfterDrag},
            {"singleClickPaste", clamped.singleClickPaste},
            {"windowPositionMode", clamped.windowPositionMode},
            {"windowWidthDip", clamped.windowWidthDip},
            {"windowHeightDip", clamped.windowHeightDip},
            {"hasFixedAnchor", clamped.hasFixedAnchor},
            {"fixedX", clamped.fixedX},
            {"fixedY", clamped.fixedY},
            {"fixedMonitorDevice", clamped.fixedMonitorDevice},
            {"lockWindowBounds", clamped.lockWindowBounds}
        });
    return saved;
}

void ClipboardManager::setEnabled(bool enabled) {
    auto s = getSettings();
    s.enabled = enabled;
    m_enabled.store(enabled, std::memory_order_release);
    {
        std::lock_guard<std::mutex> lock(m_settingsMutex);
        m_settings.enabled = enabled;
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

void ClipboardManager::syncSystemClipboardIfNeeded() {
    if (!m_initialized.load(std::memory_order_acquire) || !m_enabled.load(std::memory_order_acquire)) {
        return;
    }
    const DWORD seq = GetClipboardSequenceNumber();
    if (seq == 0 || seq == m_lastProcessedSeq) {
        return;
    }
    if (seq == m_suppressedSeq.load(std::memory_order_acquire)) {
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

    // 2. 极速短持锁打开系统剪贴板；若源软件（微信/浏览器/Office）仍在持锁，绝不提前标记已处理，
    //    通过非阻塞指数退避定时器重试（最多 5 次），彻底杜绝抢锁失败漏抓最新复制。
    bool opened = false;
    for (int attempt = 0; attempt < 3; ++attempt) {
        if (OpenClipboard(m_listenerHwnd)) {
            opened = true;
            break;
        }
        Sleep(8);
    }
    if (!opened) {
        if (m_listenerHwnd && IsWindow(m_listenerHwnd) && m_openRetryCount < kMaxOpenRetries) {
            static constexpr UINT kRetryDelaysMs[kMaxOpenRetries] = {60, 120, 200, 320, 500};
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

    struct ClipboardGuard {
        ~ClipboardGuard() { CloseClipboard(); }
    } clipGuard;

    // 3. 严格尊重 Windows 官方隐私协议（密码管理器自动免录）
    if ((m_fmtExcludeMonitor != 0 && IsClipboardFormatAvailable(m_fmtExcludeMonitor)) ||
        (m_fmtViewerIgnore != 0 && IsClipboardFormatAvailable(m_fmtViewerIgnore))) {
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

    PendingCaptureTask task{};
    task.sourceApp = std::move(sourceProc.exeName);
    task.sourceExePath = std::move(sourceProc.exePath);

    // 4. 优先级抓取：图片 (PNG / CF_DIBV5 / CF_DIB) -> 文件列表 (CF_HDROP) -> 文本 (CF_UNICODETEXT)
    // 注意：截图工具（Tools3000 / 微信 / QQ / 浏览器「复制图像」）常同时写入 CF_DIB 与临时 PNG 的 CF_HDROP；
    // 资源管理器复制文件仅写 CF_HDROP 不写位图格式。因此图片必须优先于 CF_HDROP 判定，避免截图误归入「文件」分类！
    if (snap.captureImages) {
        const size_t maxImgBytes = static_cast<size_t>(snap.maxImageMb) * 1024u * 1024u;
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
                        task.kind = 1; // Image
                        enqueueTask(std::move(task));
                        return;
                    }
                }
            }
        }
        if (IsClipboardFormatAvailable(CF_DIBV5) || IsClipboardFormatAvailable(CF_DIB)) {
            const UINT fmt = IsClipboardFormatAvailable(CF_DIBV5) ? CF_DIBV5 : CF_DIB;
            HANDLE hDib = GetClipboardData(fmt);
            if (hDib) {
                const SIZE_T sz = GlobalSize(hDib);
                // 未压缩 DIB 可能大于 PNG，放宽至 maxImageMb * 4 (上限 96MB) 交由后台压缩后再校验 PNG 上限
                const size_t maxRawDib = (std::min)(maxImgBytes * 4u, static_cast<size_t>(96u * 1024u * 1024u));
                if (sz >= sizeof(BITMAPINFOHEADER) && sz <= maxRawDib) {
                    const void* ptr = GlobalLock(hDib);
                    if (ptr) {
                        task.rawDibBytes.resize(sz);
                        std::memcpy(task.rawDibBytes.data(), ptr, sz);
                        GlobalUnlock(hDib);
                        task.kind = 1; // Image
                        enqueueTask(std::move(task));
                        return;
                    }
                }
            }
        }
    }

    if (snap.captureFiles && IsClipboardFormatAvailable(CF_HDROP)) {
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
                    // 同步捕获 CF_HTML / CF_RTF 富文本样式（严格封顶 512 KB 杜绝内存突刺）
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
                    grabNullTermBytes(m_fmtRtf, task.rawRtfBytes);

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
        PendingCaptureTask task{};
        {
            std::unique_lock<std::mutex> lock(m_queueMutex);
            m_queueCv.wait(lock, st, [this]() { return !m_queue.empty(); });
            if (st.stop_requested()) break;
            if (m_queue.empty()) continue;
            task = std::move(m_queue.front());
            m_queue.pop_front();
        }
        const bool heavyTask =
            (task.kind == 1) ||
            (task.rawDibBytes.capacity() >= 65536u) ||
            (task.rawPngBytes.capacity() >= 65536u) ||
            (task.rawHtmlBytes.capacity() >= 65536u) ||
            (task.rawRtfBytes.capacity() >= 65536u) ||
            (task.textUtf8.capacity() >= 65536u);
        try {
            processTask(task);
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

void ClipboardManager::processTask(PendingCaptureTask& task) {
    const ClipboardSettings snap = getSettings();
    uint64_t addedId = 0;

    if (task.kind == 1) {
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
        const std::string fileName = hashHex.substr(0, 20) + ".png";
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

        addedId = t3k_clip_add_item(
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
            "");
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
           className == L"Tools3000_TrayWindow" ||
           className == L"Tools3000_GestureOverlay" ||
           className == L"Tools3000_GestureTrail" ||
           className == L"Tools3000_Keycast" ||
           className == L"Tools3000_KeycastOverlay" ||
           className == L"Tools3000_PinGroupBar" ||
           className == L"Tools3000_PinWindow" ||
           className == L"Tools3000_PinContextMenu" ||
           className == L"Tools3000_RadialMenu" ||
           className == L"Tools3000_QuickLook" ||
           className == L"Tools3000_QuickLookWindow" ||
           className == L"Tools3000_ScrollCapture" ||
           className == L"Tools3000_ClipboardWindow" ||
           className == L"Progman" ||
           className == L"WorkerW" ||
           className == L"NotifyIconOverflowWindow" ||
           className == L"TopLevelWindowForOverflowXamlIsland";
}

bool ClipboardManager::isDesktopShellClass(std::wstring_view className) noexcept {
    return className == L"Progman" || className == L"WorkerW";
}

namespace {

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

HWND ClipboardManager::normalizeValidTargetHwnd(HWND candidate, HWND selfHwnd) noexcept {
    if (!candidate || !IsWindow(candidate)) return nullptr;
    HWND root = GetAncestor(candidate, GA_ROOT);
    if (!root || !IsWindow(root)) {
        root = candidate;
    }
    if (selfHwnd && (root == selfHwnd || IsChild(selfHwnd, root))) {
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

nlohmann::json ClipboardManager::queryItems(
    const std::string& query, const std::string& kind, uint32_t limit, uint32_t offset,
    const std::string& groupId, bool excludePinned) const {
    if (!m_initialized.load(std::memory_order_acquire)) {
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
    if (!m_initialized.load(std::memory_order_acquire)) return nlohmann::json();
    const std::string raw = consumeRustJsonString(t3k_clip_get_item_json(id));
    if (raw.empty()) return nlohmann::json();
    try {
        return nlohmann::json::parse(raw);
    } catch (...) {
        return nlohmann::json();
    }
}

int ClipboardManager::togglePin(uint64_t id) {
    if (!m_initialized.load(std::memory_order_acquire)) return -1;
    const int res = t3k_clip_toggle_pin(id);
    if (res >= 0) {
        notifyChanged({{"id", id}, {"pinned", res == 1}});
    }
    return res;
}

bool ClipboardManager::deleteItem(uint64_t id) {
    if (!m_initialized.load(std::memory_order_acquire)) return false;
    const bool ok = t3k_clip_delete_item(id) != 0;
    if (ok) {
        notifyChanged({{"deletedId", id}});
    }
    return ok;
}

uint32_t ClipboardManager::deleteItems(const std::vector<uint64_t>& ids, bool skipPinned) {
    if (!m_initialized.load(std::memory_order_acquire) || ids.empty()) return 0;
    const uint32_t removed = t3k_clip_delete_items_batch(
        ids.data(), static_cast<uint32_t>(ids.size()), skipPinned ? 1 : 0);
    if (removed > 0) {
        notifyChanged({{"batchDeleted", removed}});
    }
    return removed;
}

bool ClipboardManager::updateItemText(uint64_t id, const std::string& newTextUtf8) {
    if (!m_initialized.load(std::memory_order_acquire) || id == 0) return false;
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
    const std::string raw = consumeRustJsonString(t3k_clip_list_groups_json());
    try {
        return nlohmann::json::parse(raw);
    } catch (...) {
        return {{"groups", nlohmann::json::array()}};
    }
}

nlohmann::json ClipboardManager::createGroup(const std::string& nameUtf8) {
    if (!m_initialized.load(std::memory_order_acquire) || nameUtf8.empty()) {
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
    if (!m_initialized.load(std::memory_order_acquire)) return false;
    const bool ok = t3k_clip_rename_group(groupId.c_str(), newNameUtf8.c_str()) != 0;
    if (ok) {
        notifyChanged({{"groupsChanged", true}});
    }
    return ok;
}

bool ClipboardManager::deleteGroup(const std::string& groupId) {
    if (!m_initialized.load(std::memory_order_acquire)) return false;
    const bool ok = t3k_clip_delete_group(groupId.c_str()) != 0;
    if (ok) {
        notifyChanged({{"groupsChanged", true}});
    }
    return ok;
}

uint32_t ClipboardManager::setItemsGroup(const std::vector<uint64_t>& ids, const std::string& groupId) {
    if (!m_initialized.load(std::memory_order_acquire) || ids.empty()) return 0;
    const uint32_t updated = t3k_clip_set_items_group(
        ids.data(), static_cast<uint32_t>(ids.size()), groupId.c_str());
    if (updated > 0) {
        notifyChanged({{"groupsChanged", true}, {"updated", updated}});
    }
    return updated;
}

uint32_t ClipboardManager::clearHistory(bool keepPinned) {
    if (!m_initialized.load(std::memory_order_acquire)) return 0;
    const uint32_t removed = t3k_clip_clear_history(keepPinned ? 1 : 0);
    notifyChanged({{"cleared", true}, {"removed", removed}});
    return removed;
}

nlohmann::json ClipboardManager::getStats() const {
    if (!m_initialized.load(std::memory_order_acquire)) {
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

namespace {

bool openClipboardWithRetry(HWND ownerHwnd, int maxAttempts = 8, DWORD sleepMs = 10) noexcept {
    for (int attempt = 0; attempt < maxAttempts; ++attempt) {
        if (OpenClipboard(ownerHwnd)) {
            return true;
        }
        Sleep(sleepMs);
    }
    return false;
}

}  // namespace

bool ClipboardManager::writeTextToSystemClipboard(
    const std::wstring& wtext,
    const std::vector<uint8_t>& htmlBytes,
    const std::vector<uint8_t>& rtfBytes) {
    if (!openClipboardWithRetry(m_listenerHwnd)) {
        LOG_WARN("ClipboardManager: OpenClipboard failed when writing text (err={})", GetLastError());
        return false;
    }
    struct Guard { ~Guard() { CloseClipboard(); } } guard;
    EmptyClipboard();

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
    if (!SetClipboardData(CF_UNICODETEXT, hMem)) {
        GlobalFree(hMem);
        return false;
    }

    auto setNullTermFormat = [](UINT fmt, const std::vector<uint8_t>& raw) {
        if (fmt == 0 || raw.empty()) return;
        const bool hasNul = (raw.back() == 0);
        const size_t allocSize = raw.size() + (hasNul ? 0u : 1u);
        HGLOBAL hBuf = GlobalAlloc(GMEM_MOVEABLE, allocSize);
        if (!hBuf) return;
        auto* p = static_cast<uint8_t*>(GlobalLock(hBuf));
        if (!p) {
            GlobalFree(hBuf);
            return;
        }
        std::memcpy(p, raw.data(), raw.size());
        if (!hasNul) p[raw.size()] = 0;
        GlobalUnlock(hBuf);
        if (!SetClipboardData(fmt, hBuf)) {
            GlobalFree(hBuf);
        }
    };
    setNullTermFormat(m_fmtHtml, htmlBytes);
    setNullTermFormat(m_fmtRtf, rtfBytes);

    m_suppressedSeq.store(GetClipboardSequenceNumber(), std::memory_order_release);
    return true;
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

    if (!openClipboardWithRetry(m_listenerHwnd)) {
        LOG_WARN("ClipboardManager: OpenClipboard failed when writing files (err={})", GetLastError());
        GlobalFree(hDrop);
        return false;
    }
    struct Guard { ~Guard() { CloseClipboard(); } } guard;
    EmptyClipboard();
    if (!SetClipboardData(CF_HDROP, hDrop)) {
        GlobalFree(hDrop);
        return false;
    }
    m_suppressedSeq.store(GetClipboardSequenceNumber(), std::memory_order_release);
    return true;
}

bool ClipboardManager::writePngImageToSystemClipboard(const std::filesystem::path& pngPath) {
    std::vector<uint8_t> dibBytes;
    std::vector<uint8_t> rawPng;
    if (!decodePngFileToDibBytes(pngPath, dibBytes, rawPng)) {
        return false;
    }

    if (!openClipboardWithRetry(m_listenerHwnd)) {
        LOG_WARN("ClipboardManager: OpenClipboard failed when writing image (err={})", GetLastError());
        return false;
    }
    struct Guard { ~Guard() { CloseClipboard(); } } guard;
    EmptyClipboard();

    bool anyOk = false;
    if (!dibBytes.empty()) {
        HGLOBAL hDib = GlobalAlloc(GMEM_MOVEABLE, dibBytes.size());
        if (hDib) {
            void* p = GlobalLock(hDib);
            if (p) {
                std::memcpy(p, dibBytes.data(), dibBytes.size());
                GlobalUnlock(hDib);
                if (SetClipboardData(CF_DIB, hDib)) {
                    anyOk = true;
                } else {
                    GlobalFree(hDib);
                }
            } else {
                GlobalFree(hDib);
            }
        }
    }
    if (m_fmtPng != 0 && !rawPng.empty()) {
        HGLOBAL hPng = GlobalAlloc(GMEM_MOVEABLE, rawPng.size());
        if (hPng) {
            void* p = GlobalLock(hPng);
            if (p) {
                std::memcpy(p, rawPng.data(), rawPng.size());
                GlobalUnlock(hPng);
                if (SetClipboardData(m_fmtPng, hPng)) {
                    anyOk = true;
                } else {
                    GlobalFree(hPng);
                }
            } else {
                GlobalFree(hPng);
            }
        }
    }
    if (anyOk) {
        m_suppressedSeq.store(GetClipboardSequenceNumber(), std::memory_order_release);
    }
    return anyOk;
}

void ClipboardManager::sendCtrlVPasteAsync(HWND targetHwnd) {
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

    std::thread([resolvedTarget, sameProcess, targetExe, activationDone, alreadyActiveAtTarget]() {
        constexpr DWORD kPollStepMs = 10;
        constexpr DWORD kMaxDispatchWaitMs = 150;
        constexpr DWORD kMaxForegroundWaitMs = 220;
        constexpr DWORD kPostFocusSettleMs = 25;
        constexpr DWORD kNoActivateSettleMs = 15;
        constexpr DWORD kSameProcessWebViewSettleMs = 35;

        bool targetActive = alreadyActiveAtTarget;
        if (alreadyActiveAtTarget) {
            // 无焦点悬浮剪贴板快车道：目标重命名框/编辑器全程未失焦，
            // 先确保双击/单击左键已完全抬起（上限 40ms），再静候 15ms 剪贴板落定即零抖动直贴！
            for (int i = 0; i < 5 && (GetAsyncKeyState(VK_LBUTTON) & 0x8000) != 0; ++i) {
                Sleep(8);
            }
            Sleep(kNoActivateSettleMs);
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

            // 3. 前台到位后留出稳定缓冲，让 WebView2 / 目标输入控件完成焦点与光标落位
            Sleep(sameProcess ? kSameProcessWebViewSettleMs : kPostFocusSettleMs);
        }

        // 安全守卫：若前台依然停留在剪贴板窗自身，绝不把 Ctrl+V 误贴进剪贴板搜索框
        const HWND fgNow = GetForegroundWindow();
        wchar_t fgCls[64]{};
        if (fgNow && GetClassNameW(fgNow, fgCls, static_cast<int>(std::size(fgCls))) > 0 &&
            std::wstring_view(fgCls) == L"Tools3000_ClipboardWindow") {
            LOG_WARN("ClipboardManager: aborted auto Ctrl+V because clipboard window still holds foreground (targetExe={})",
                     targetExe);
            return;
        }

        // 4. 仅释放当前实际处于按下态的残留修饰键（避免无故发送孤立 Alt KEYUP 误激活目标菜单栏），
        //    随后附带真实硬件扫描码发送 Ctrl+V，通吃原生 Edit 重命名框与现代 Web/WinUI/IME 应用。
        std::vector<INPUT> inputs;
        inputs.reserve(10);
        auto appendKey = [&inputs](WORD vk, DWORD flags) {
            INPUT in{};
            in.type = INPUT_KEYBOARD;
            in.ki.wVk = vk;
            in.ki.wScan = static_cast<WORD>(MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
            in.ki.dwFlags = flags;
            inputs.push_back(in);
        };

        if ((GetAsyncKeyState(VK_MENU) & 0x8000) != 0) appendKey(VK_MENU, KEYEVENTF_KEYUP);
        if ((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) appendKey(VK_SHIFT, KEYEVENTF_KEYUP);
        if ((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) appendKey(VK_LWIN, KEYEVENTF_KEYUP);
        if ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0) appendKey(VK_RWIN, KEYEVENTF_KEYUP);

        appendKey(VK_CONTROL, 0);
        appendKey('V', 0);
        appendKey('V', KEYEVENTF_KEYUP);
        appendKey(VK_CONTROL, KEYEVENTF_KEYUP);

        const UINT sent = SendInput(static_cast<UINT>(inputs.size()), inputs.data(), sizeof(INPUT));
        LOG_INFO("ClipboardManager: dispatched auto Ctrl+V (targetExe={}, fgReady={}, sent={}/{})",
                 targetExe, targetActive, sent, inputs.size());
    }).detach();
}

bool ClipboardManager::activateItem(uint64_t id, bool plainTextOnly, bool autoPaste, HWND targetHwnd) {
    const auto item = getItem(id);
    if (!item.is_object()) return false;

    const std::string kind = item.value("kind", "text");
    bool ok = false;

    if (kind == "image" && !plainTextOnly) {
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

    if (ok && autoPaste) {
        sendCtrlVPasteAsync(targetHwnd);
    }
    return ok;
}

bool ClipboardManager::activateItemsBatch(
    const std::vector<uint64_t>& ids,
    const std::string& separator,
    bool autoPaste,
    HWND targetHwnd) {
    if (ids.empty()) return false;
    std::string combined;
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
        ++added;
    }
    if (added == 0 || combined.empty()) return false;

    const bool ok = writeTextToSystemClipboard(tools3000::core::WinUtils::utf8ToWstring(combined));
    if (ok && autoPaste) {
        sendCtrlVPasteAsync(targetHwnd);
    }
    return ok;
}

}  // namespace tools3000::clipboard
