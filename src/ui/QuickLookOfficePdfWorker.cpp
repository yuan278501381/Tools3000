#include "ui/QuickLookOfficePdfWorker.h"
#include "common/SafePathProbe.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <bcrypt.h>
#include <oaidl.h>
#include <objbase.h>
#include <ole2.h>
#include <oleauto.h>
#include <nlohmann/json.hpp>

#include <algorithm>
#include <array>
#include <atomic>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <mutex>
#include <vector>

#pragma comment(lib, "bcrypt.lib")
#pragma comment(lib, "ole32.lib")
#pragma comment(lib, "oleaut32.lib")

namespace tools3000::ui {

namespace {

constexpr uint64_t kMaxConvertibleOfficeBytes = 128ULL * 1024ULL * 1024ULL;
constexpr size_t kDefaultCacheMaxFiles = 24;
constexpr uint64_t kDefaultCacheMaxBytes = 160ULL * 1024ULL * 1024ULL;
constexpr uint64_t kMinValidPdfBytes = 65;

std::atomic<uint64_t> g_officePdfCancelGen{0};

bool isPresentationExtension(std::string_view lowerExt) noexcept {
    return lowerExt == "ppt" || lowerExt == "pptx" || lowerExt == "pptm" ||
           lowerExt == "ppsx" || lowerExt == "dps";
}

bool isWordDocumentExtension(std::string_view lowerExt) noexcept {
    return lowerExt == "doc" || lowerExt == "docx" || lowerExt == "docm" ||
           lowerExt == "wps" || lowerExt == "rtf";
}

std::string sha256HexUtf8(std::string_view input) {
    BCRYPT_ALG_HANDLE hAlg = nullptr;
    BCRYPT_HASH_HANDLE hHash = nullptr;
    std::array<uint8_t, 32> digest{};
    bool ok = false;

    if (BCRYPT_SUCCESS(BCryptOpenAlgorithmProvider(&hAlg, BCRYPT_SHA256_ALGORITHM, nullptr, 0))) {
        DWORD objLen = 0;
        DWORD cbData = 0;
        if (BCRYPT_SUCCESS(BCryptGetProperty(
                hAlg, BCRYPT_OBJECT_LENGTH, reinterpret_cast<PUCHAR>(&objLen), sizeof(objLen), &cbData, 0)) &&
            objLen > 0) {
            std::vector<uint8_t> hashObj(objLen);
            if (BCRYPT_SUCCESS(BCryptCreateHash(
                    hAlg, &hHash, hashObj.data(), objLen, nullptr, 0, 0))) {
                auto* ptr = reinterpret_cast<PUCHAR>(const_cast<char*>(input.data()));
                if ((input.empty() || BCRYPT_SUCCESS(BCryptHashData(
                        hHash, ptr, static_cast<ULONG>(input.size()), 0))) &&
                    BCRYPT_SUCCESS(BCryptFinishHash(
                        hHash, digest.data(), static_cast<ULONG>(digest.size()), 0))) {
                    ok = true;
                }
                BCryptDestroyHash(hHash);
            }
        }
        BCryptCloseAlgorithmProvider(hAlg, 0);
    }

    if (!ok) {
        // 极端情况下 CNG 不可用时的确定性 128-bit FNV-1a 回退，避免返回空键
        uint64_t h1 = 14695981039346656037ULL;
        uint64_t h2 = 1099511628211ULL;
        for (unsigned char c : input) {
            h1 = (h1 ^ c) * 1099511628211ULL;
            h2 = (h2 ^ static_cast<uint64_t>(c + 0x9Eu)) * 14695981039346656037ULL;
        }
        char fallback[33]{};
        std::snprintf(fallback, sizeof(fallback), "%016llx%016llx",
                      static_cast<unsigned long long>(h1),
                      static_cast<unsigned long long>(h2));
        return fallback;
    }

    static constexpr char kHex[] = "0123456789abcdef";
    std::string hex;
    hex.resize(64);
    for (size_t i = 0; i < digest.size(); ++i) {
        hex[i * 2] = kHex[(digest[i] >> 4) & 0x0Fu];
        hex[i * 2 + 1] = kHex[digest[i] & 0x0Fu];
    }
    return hex;
}

std::wstring normalizeCanonicalLowerPath(const std::wstring& filePath) {
    if (filePath.empty()) return {};
    std::wstring full = filePath;
    const DWORD needed = GetFullPathNameW(filePath.c_str(), 0, nullptr, nullptr);
    if (needed > 1 && needed < 32768) {
        std::wstring buf(needed, L'\0');
        const DWORD written = GetFullPathNameW(filePath.c_str(), needed, buf.data(), nullptr);
        if (written > 0 && written < needed) {
            buf.resize(written);
            full = std::move(buf);
        }
    }
    for (wchar_t& ch : full) {
        if (ch == L'/') ch = L'\\';
    }
    return tools3000::core::WinUtils::toLower(full);
}

std::string extractLowerExtNoDot(const std::wstring& filePath) {
    std::filesystem::path p(filePath);
    std::wstring ext = p.extension().wstring();
    if (!ext.empty() && ext[0] == L'.') ext.erase(0, 1);
    return tools3000::core::WinUtils::toLower(tools3000::core::WinUtils::wstringToUtf8(ext));
}

bool isValidCachedPdfFile(const std::filesystem::path& pdfPath) noexcept {
    HANDLE hFile = CreateFileW(
        pdfPath.wstring().c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) return false;

    LARGE_INTEGER sz{};
    char header[5]{};
    DWORD bytesRead = 0;
    const bool valid =
        GetFileSizeEx(hFile, &sz) &&
        static_cast<uint64_t>(sz.QuadPart) >= kMinValidPdfBytes &&
        ReadFile(hFile, header, sizeof(header), &bytesRead, nullptr) &&
        bytesRead == sizeof(header) &&
        std::memcmp(header, "%PDF-", 5) == 0;
    CloseHandle(hFile);
    return valid;
}

void touchFileModifiedTimeNow(const std::filesystem::path& filePath) noexcept {
    HANDLE hFile = CreateFileW(
        filePath.wstring().c_str(),
        FILE_WRITE_ATTRIBUTES,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        nullptr);
    if (hFile == INVALID_HANDLE_VALUE) return;
    FILETIME ft{};
    GetSystemTimeAsFileTime(&ft);
    SetFileTime(hFile, nullptr, nullptr, &ft);
    CloseHandle(hFile);
}

bool fileExistsRegular(const std::wstring& path) noexcept {
    if (path.empty()) return false;
    const DWORD attrs = GetFileAttributesW(path.c_str());
    return attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0;
}

std::wstring readRegistryStringValue(HKEY root, const wchar_t* subKey, const wchar_t* valueName, REGSAM extraSam = 0) {
    HKEY hKey = nullptr;
    if (RegOpenKeyExW(root, subKey, 0, KEY_READ | extraSam, &hKey) != ERROR_SUCCESS || !hKey) {
        return {};
    }
    DWORD type = 0;
    DWORD cb = 0;
    std::wstring out;
    if (RegQueryValueExW(hKey, valueName, nullptr, &type, nullptr, &cb) == ERROR_SUCCESS &&
        (type == REG_SZ || type == REG_EXPAND_SZ) && cb >= sizeof(wchar_t) && cb <= 65536) {
        std::wstring buf(cb / sizeof(wchar_t), L'\0');
        if (RegQueryValueExW(hKey, valueName, nullptr, &type, reinterpret_cast<LPBYTE>(buf.data()), &cb) == ERROR_SUCCESS) {
            while (!buf.empty() && buf.back() == L'\0') buf.pop_back();
            if (type == REG_EXPAND_SZ && !buf.empty()) {
                const DWORD expLen = ExpandEnvironmentStringsW(buf.c_str(), nullptr, 0);
                if (expLen > 1 && expLen < 32768) {
                    std::wstring expanded(expLen, L'\0');
                    const DWORD written = ExpandEnvironmentStringsW(buf.c_str(), expanded.data(), expLen);
                    if (written > 0 && written <= expLen) {
                        while (!expanded.empty() && expanded.back() == L'\0') expanded.pop_back();
                        buf = std::move(expanded);
                    }
                }
            }
            out = std::move(buf);
        }
    }
    RegCloseKey(hKey);
    return out;
}

std::wstring queryEnvVarW(const wchar_t* name) {
    const DWORD len = GetEnvironmentVariableW(name, nullptr, 0);
    if (len == 0 || len > 32768) return {};
    std::wstring buf(len, L'\0');
    const DWORD written = GetEnvironmentVariableW(name, buf.data(), len);
    if (written == 0 || written >= len) return {};
    buf.resize(written);
    return buf;
}

std::wstring findLibreOfficeSofficeExe() {
    auto tryCandidateDirOrExe = [](const std::wstring& raw) -> std::wstring {
        if (raw.empty()) return {};
        std::wstring cleaned = raw;
        if (cleaned.size() >= 2 && cleaned.front() == L'"' && cleaned.back() == L'"') {
            cleaned = cleaned.substr(1, cleaned.size() - 2);
        }
        if (fileExistsRegular(cleaned)) return cleaned;
        std::filesystem::path base(cleaned);
        const std::filesystem::path direct = base / L"soffice.exe";
        if (fileExistsRegular(direct.wstring())) return direct.wstring();
        const std::filesystem::path inProg = base / L"program" / L"soffice.exe";
        if (fileExistsRegular(inProg.wstring())) return inProg.wstring();
        return {};
    };

    // 1. 注册表 HKLM\SOFTWARE\LibreOffice\UNO\InstallPath & App Paths
    for (REGSAM view : {KEY_WOW64_64KEY, KEY_WOW64_32KEY}) {
        if (auto p = tryCandidateDirOrExe(readRegistryStringValue(
                HKEY_LOCAL_MACHINE, L"SOFTWARE\\LibreOffice\\UNO\\InstallPath", nullptr, view)); !p.empty()) {
            return p;
        }
        if (auto p = tryCandidateDirOrExe(readRegistryStringValue(
                HKEY_LOCAL_MACHINE, L"SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\soffice.exe", nullptr, view)); !p.empty()) {
            return p;
        }
        // 枚举 HKLM\SOFTWARE\LibreOffice\LibreOffice\<version>\Path
        HKEY hLo = nullptr;
        if (RegOpenKeyExW(HKEY_LOCAL_MACHINE, L"SOFTWARE\\LibreOffice\\LibreOffice", 0, KEY_READ | view, &hLo) == ERROR_SUCCESS && hLo) {
            wchar_t subName[128]{};
            DWORD subLen = static_cast<DWORD>(std::size(subName));
            for (DWORD idx = 0; RegEnumKeyExW(hLo, idx, subName, &subLen, nullptr, nullptr, nullptr, nullptr) == ERROR_SUCCESS; ++idx) {
                std::wstring verKey = std::wstring(L"SOFTWARE\\LibreOffice\\LibreOffice\\") + subName;
                if (auto p = tryCandidateDirOrExe(readRegistryStringValue(HKEY_LOCAL_MACHINE, verKey.c_str(), L"Path", view)); !p.empty()) {
                    RegCloseKey(hLo);
                    return p;
                }
                subLen = static_cast<DWORD>(std::size(subName));
            }
            RegCloseKey(hLo);
        }
    }

    // 2. 常见默认安装路径
    for (const wchar_t* envName : {L"ProgramFiles", L"ProgramFiles(x86)"}) {
        const std::wstring pf = queryEnvVarW(envName);
        if (pf.empty()) continue;
        if (auto p = tryCandidateDirOrExe((std::filesystem::path(pf) / L"LibreOffice" / L"program" / L"soffice.exe").wstring()); !p.empty()) {
            return p;
        }
    }

    // 3. 系统 PATH
    wchar_t foundBuf[MAX_PATH * 4]{};
    const DWORD foundLen = SearchPathW(nullptr, L"soffice.exe", nullptr, static_cast<DWORD>(std::size(foundBuf)), foundBuf, nullptr);
    if (foundLen > 0 && foundLen < std::size(foundBuf)) {
        std::wstring cand(foundBuf, foundLen);
        if (fileExistsRegular(cand)) return cand;
    }
    return {};
}

bool hasRegisteredComProgId(const wchar_t* progId) noexcept {
    if (!progId || !*progId) return false;
    const std::wstring key = std::wstring(progId) + L"\\CLSID";
    const std::wstring clsidStr = readRegistryStringValue(HKEY_CLASSES_ROOT, key.c_str(), nullptr);
    if (clsidStr.size() < 36 || clsidStr.size() > 40) return false;
    CLSID clsid{};
    return SUCCEEDED(CLSIDFromString(clsidStr.c_str(), &clsid)) && !IsEqualCLSID(clsid, CLSID_NULL);
}

// ── 零锁只读复制与加密快速预检 ────────────────────────────────────────────────
bool copyFileZeroLockReadOnly(
    const std::wstring& srcPath,
    const std::filesystem::path& dstPath,
    uint64_t maxBytes,
    std::vector<uint8_t>& outHeaderProbe) {
    outHeaderProbe.clear();
    HANDLE hSrc = CreateFileW(
        srcPath.c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_FLAG_SEQUENTIAL_SCAN,
        nullptr);
    if (hSrc == INVALID_HANDLE_VALUE) return false;

    LARGE_INTEGER sz{};
    if (!GetFileSizeEx(hSrc, &sz) || sz.QuadPart <= 0 ||
        static_cast<uint64_t>(sz.QuadPart) > maxBytes) {
        CloseHandle(hSrc);
        return false;
    }

    HANDLE hDst = CreateFileW(
        dstPath.wstring().c_str(),
        GENERIC_WRITE,
        0,
        nullptr,
        CREATE_ALWAYS,
        FILE_ATTRIBUTE_NORMAL,
        nullptr);
    if (hDst == INVALID_HANDLE_VALUE) {
        CloseHandle(hSrc);
        return false;
    }

    std::vector<uint8_t> buf(256 * 1024);
    bool ok = true;
    uint64_t copied = 0;
    while (copied < static_cast<uint64_t>(sz.QuadPart)) {
        DWORD bytesRead = 0;
        if (!ReadFile(hSrc, buf.data(), static_cast<DWORD>(buf.size()), &bytesRead, nullptr)) {
            ok = false;
            break;
        }
        if (bytesRead == 0) break;
        if (outHeaderProbe.size() < 256 * 1024) {
            const size_t keep = (std::min<size_t>)(bytesRead, 256 * 1024 - outHeaderProbe.size());
            outHeaderProbe.insert(outHeaderProbe.end(), buf.data(), buf.data() + keep);
        }
        DWORD bytesWritten = 0;
        if (!WriteFile(hDst, buf.data(), bytesRead, &bytesWritten, nullptr) || bytesWritten != bytesRead) {
            ok = false;
            break;
        }
        copied += bytesRead;
    }

    CloseHandle(hDst);
    CloseHandle(hSrc);
    if (!ok || copied == 0) {
        std::error_code ec;
        std::filesystem::remove(dstPath, ec);
        return false;
    }
    SetFileAttributesW(dstPath.wstring().c_str(), FILE_ATTRIBUTE_READONLY);
    return true;
}

bool containsWideAsciiNeedle(const std::vector<uint8_t>& buf, std::string_view needle) noexcept {
    if (needle.empty() || buf.size() < needle.size() * 2) return false;
    std::vector<uint8_t> u16(needle.size() * 2, 0);
    for (size_t i = 0; i < needle.size(); ++i) u16[i * 2] = static_cast<uint8_t>(needle[i]);
    return std::search(buf.begin(), buf.end(), u16.begin(), u16.end()) != buf.end();
}

bool probeOfficeFileEncrypted(const std::vector<uint8_t>& probe) noexcept {
    static constexpr uint8_t kOle2Sig[8] = {0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1};
    if (probe.size() < 512 || std::memcmp(probe.data(), kOle2Sig, 8) != 0) {
        return false;
    }
    if (containsWideAsciiNeedle(probe, "EncryptedPackage") ||
        containsWideAsciiNeedle(probe, "EncryptionInfo") ||
        containsWideAsciiNeedle(probe, "DRMEncryptedTransform")) {
        return true;
    }
    // PowerPoint 97-2003 RT_CurrentUserAtom 加密标记 (0x0FF6 + headerToken 0xF3D1C4DF)
    static constexpr uint8_t kPptEncSeq[4] = {0xDF, 0xC4, 0xD1, 0xF3};
    if (std::search(probe.begin(), probe.end(), std::begin(kPptEncSeq), std::end(kPptEncSeq)) != probe.end() &&
        containsWideAsciiNeedle(probe, "Current User")) {
        return true;
    }
    return false;
}

// ── LibreOffice 无头转换（独立临时 UserInstallation URI）──────────────────────
std::wstring encodeFileUriForLibreOffice(const std::filesystem::path& dirPath) {
    std::string utf8 = tools3000::core::WinUtils::pathToUtf8(dirPath);
    for (char& c : utf8) {
        if (c == '\\') c = '/';
    }
    std::string encoded = "file:///";
    static constexpr char kHex[] = "0123456789ABCDEF";
    for (size_t i = 0; i < utf8.size(); ++i) {
        const unsigned char ch = static_cast<unsigned char>(utf8[i]);
        if (i == 0 && ch == '/') continue;
        const bool safe =
            (ch >= 'A' && ch <= 'Z') || (ch >= 'a' && ch <= 'z') || (ch >= '0' && ch <= '9') ||
            ch == '/' || ch == ':' || ch == '-' || ch == '_' || ch == '.' || ch == '~';
        if (safe) {
            encoded.push_back(static_cast<char>(ch));
        } else {
            encoded.push_back('%');
            encoded.push_back(kHex[(ch >> 4) & 0x0Fu]);
            encoded.push_back(kHex[ch & 0x0Fu]);
        }
    }
    return tools3000::core::WinUtils::utf8ToWstring(encoded);
}

bool convertViaLibreOffice(
    const std::wstring& sofficeExe,
    const std::filesystem::path& inputCopyPath,
    const std::filesystem::path& workDir,
    uint32_t timeoutMs,
    std::filesystem::path& outPdfPath,
    bool& outTimedOut) {
    outTimedOut = false;
    std::error_code ec;
    const std::filesystem::path profileDir = workDir / L"lo_profile";
    const std::filesystem::path outDir = workDir / L"lo_out";
    std::filesystem::create_directories(profileDir, ec);
    std::filesystem::create_directories(outDir, ec);

    const std::wstring profileUri = encodeFileUriForLibreOffice(profileDir);
    std::wstring cmdLine =
        L"\"" + sofficeExe + L"\" -env:UserInstallation=" + profileUri +
        L" --headless --nologo --nodefault --nofirststartwizard --norestore"
        L" --convert-to pdf --outdir \"" + outDir.wstring() + L"\" \"" + inputCopyPath.wstring() + L"\"";

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    PROCESS_INFORMATION pi{};

    if (!CreateProcessW(
            sofficeExe.c_str(),
            cmdLine.data(),
            nullptr,
            nullptr,
            FALSE,
            CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS,
            nullptr,
            workDir.wstring().c_str(),
            &si,
            &pi)) {
        LOG_WARN("QuickLookOfficePdf: failed to launch LibreOffice soffice.exe, err={}", GetLastError());
        return false;
    }

    tools3000::core::WinUtils::assignProcessToCurrentJob(pi.hProcess);
    CloseHandle(pi.hThread);

    const DWORD waitMs = std::clamp(timeoutMs, 3000u, 30000u);
    const DWORD waitRes = WaitForSingleObject(pi.hProcess, waitMs);
    if (waitRes == WAIT_TIMEOUT) {
        outTimedOut = true;
        TerminateProcess(pi.hProcess, 1);
        WaitForSingleObject(pi.hProcess, 1500);
        CloseHandle(pi.hProcess);
        LOG_WARN("QuickLookOfficePdf: LibreOffice conversion timed out after {} ms", waitMs);
        return false;
    }
    CloseHandle(pi.hProcess);

    const std::filesystem::path expectedPdf = outDir / (inputCopyPath.stem().wstring() + L".pdf");
    if (isValidCachedPdfFile(expectedPdf)) {
        outPdfPath = expectedPdf;
        return true;
    }

    for (const auto& entry : std::filesystem::directory_iterator(outDir, ec)) {
        if (!entry.is_regular_file(ec)) continue;
        const std::wstring ext = tools3000::core::WinUtils::toLower(entry.path().extension().wstring());
        if (ext == L".pdf" && isValidCachedPdfFile(entry.path())) {
            outPdfPath = entry.path();
            return true;
        }
    }
    return false;
}

// ── 延迟绑定 IDispatch + SEH 保护 COM 自动化辅助（0 外部 Office 头文件）────────
HRESULT sehGetDispId(IDispatch* disp, const wchar_t* name, DISPID* outId) noexcept {
    if (!disp || !name || !outId) return E_POINTER;
    LPOLESTR member = const_cast<LPOLESTR>(name);
    __try {
        return disp->GetIDsOfNames(IID_NULL, &member, 1, LOCALE_USER_DEFAULT, outId);
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return E_FAIL;
    }
}

HRESULT sehDispatchInvoke(
    IDispatch* disp,
    DISPID dispId,
    WORD flags,
    DISPPARAMS* params,
    VARIANT* result) noexcept {
    if (!disp || !params) return E_POINTER;
    __try {
        EXCEPINFO excep{};
        UINT argErr = 0;
        const HRESULT hr = disp->Invoke(dispId, IID_NULL, LOCALE_USER_DEFAULT, flags, params, result, &excep, &argErr);
        if (excep.bstrSource) SysFreeString(excep.bstrSource);
        if (excep.bstrDescription) SysFreeString(excep.bstrDescription);
        if (excep.bstrHelpFile) SysFreeString(excep.bstrHelpFile);
        return hr;
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        return E_FAIL;
    }
}

void sehSafeRelease(IUnknown* unk) noexcept {
    if (!unk) return;
    __try {
        unk->Release();
    } __except (EXCEPTION_EXECUTE_HANDLER) {}
}

struct ScopedDispatch {
    IDispatch* ptr = nullptr;
    ScopedDispatch() = default;
    explicit ScopedDispatch(IDispatch* p) noexcept : ptr(p) {}
    ~ScopedDispatch() { reset(); }
    ScopedDispatch(const ScopedDispatch&) = delete;
    ScopedDispatch& operator=(const ScopedDispatch&) = delete;
    void reset(IDispatch* p = nullptr) noexcept {
        if (ptr) sehSafeRelease(ptr);
        ptr = p;
    }
    explicit operator bool() const noexcept { return ptr != nullptr; }
};

struct ScopedVariant {
    VARIANT v{};
    ScopedVariant() noexcept { VariantInit(&v); }
    ~ScopedVariant() { VariantClear(&v); }
    ScopedVariant(const ScopedVariant&) = delete;
    ScopedVariant& operator=(const ScopedVariant&) = delete;
};

HRESULT dispatchInvokeByName(
    IDispatch* disp,
    const wchar_t* name,
    WORD flags,
    VARIANT* argsReversed,
    UINT argCount,
    VARIANT* outResult = nullptr) noexcept {
    DISPID id = DISPID_UNKNOWN;
    const HRESULT hrId = sehGetDispId(disp, name, &id);
    if (FAILED(hrId)) return hrId;

    DISPPARAMS dp{};
    dp.rgvarg = argsReversed;
    dp.cArgs = argCount;
    DISPID propPutDispId = DISPID_PROPERTYPUT;
    if (flags & DISPATCH_PROPERTYPUT) {
        dp.rgdispidNamedArgs = &propPutDispId;
        dp.cNamedArgs = 1;
    }
    return sehDispatchInvoke(disp, id, flags, &dp, outResult);
}

bool dispatchGetObjectProperty(IDispatch* obj, const wchar_t* propName, ScopedDispatch& outDisp) noexcept {
    outDisp.reset();
    ScopedVariant res;
    if (FAILED(dispatchInvokeByName(obj, propName, DISPATCH_PROPERTYGET, nullptr, 0, &res.v))) {
        return false;
    }
    if (res.v.vt == VT_DISPATCH && res.v.pdispVal) {
        res.v.pdispVal->AddRef();
        outDisp.reset(res.v.pdispVal);
        return true;
    }
    return false;
}

long dispatchGetLongProperty(IDispatch* obj, const wchar_t* propName, long fallback = -1) noexcept {
    ScopedVariant res;
    if (FAILED(dispatchInvokeByName(obj, propName, DISPATCH_PROPERTYGET, nullptr, 0, &res.v))) {
        return fallback;
    }
    if (res.v.vt == VT_I4) return res.v.lVal;
    if (res.v.vt == VT_I2) return res.v.iVal;
    if (res.v.vt == VT_UI4) return static_cast<long>(res.v.ulVal);
    return fallback;
}

void dispatchTryPutLong(IDispatch* obj, const wchar_t* propName, long val) noexcept {
    VARIANT arg{};
    VariantInit(&arg);
    arg.vt = VT_I4;
    arg.lVal = val;
    (void)dispatchInvokeByName(obj, propName, DISPATCH_PROPERTYPUT, &arg, 1, nullptr);
}

void dispatchTryPutBool(IDispatch* obj, const wchar_t* propName, bool val) noexcept {
    VARIANT arg{};
    VariantInit(&arg);
    arg.vt = VT_BOOL;
    arg.boolVal = val ? VARIANT_TRUE : VARIANT_FALSE;
    (void)dispatchInvokeByName(obj, propName, DISPATCH_PROPERTYPUT, &arg, 1, nullptr);
}

bool createOrAttachComApplication(
    const wchar_t* progId,
    ScopedDispatch& outApp,
    bool& outReusedExisting) noexcept {
    outApp.reset();
    outReusedExisting = false;

    CLSID clsid{};
    if (FAILED(CLSIDFromProgID(progId, &clsid))) {
        return false;
    }

    // 优先附着已有运行实例，绝不新建冗余进程，且退出时绝不关闭用户自己的窗口
    IUnknown* activeUnk = nullptr;
    if (SUCCEEDED(GetActiveObject(clsid, nullptr, &activeUnk)) && activeUnk) {
        IDispatch* disp = nullptr;
        const HRESULT hrQi = activeUnk->QueryInterface(IID_IDispatch, reinterpret_cast<void**>(&disp));
        sehSafeRelease(activeUnk);
        if (SUCCEEDED(hrQi) && disp) {
            outApp.reset(disp);
            outReusedExisting = true;
            return true;
        }
    }

    IDispatch* newDisp = nullptr;
    const HRESULT hrCreate = CoCreateInstance(
        clsid, nullptr, CLSCTX_LOCAL_SERVER, IID_IDispatch, reinterpret_cast<void**>(&newDisp));
    if (FAILED(hrCreate) || !newDisp) {
        return false;
    }
    outApp.reset(newDisp);
    outReusedExisting = false;
    return true;
}

bool convertPresentationViaCom(
    const std::filesystem::path& inputCopyPath,
    const std::filesystem::path& tempPdfPath,
    std::string& outEngineName) {
    struct ProgCandidate { const wchar_t* progId; const char* engineName; };
    static constexpr ProgCandidate kCandidates[] = {
        {L"PowerPoint.Application", "PowerPoint"},
        {L"KWPP.Application", "WPS"},
        {L"KWPS.Application", "WPS"},
    };

    for (const auto& cand : kCandidates) {
        ScopedDispatch app;
        bool reused = false;
        if (!createOrAttachComApplication(cand.progId, app, reused)) continue;

        if (!reused) {
            dispatchTryPutLong(app.ptr, L"DisplayAlerts", 1 /* ppAlertsNone */);
        }

        ScopedDispatch presentations;
        if (!dispatchGetObjectProperty(app.ptr, L"Presentations", presentations)) {
            if (!reused) (void)dispatchInvokeByName(app.ptr, L"Quit", DISPATCH_METHOD, nullptr, 0);
            continue;
        }

        // Presentations.Open(FileName, ReadOnly=msoTrue(-1), Untitled=msoFalse(0), WithWindow=msoFalse(0))
        // IDispatch::Invoke 要求参数逆序传入
        VARIANT openArgs[4]{};
        for (auto& a : openArgs) VariantInit(&a);
        openArgs[3].vt = VT_BSTR;
        openArgs[3].bstrVal = SysAllocString(inputCopyPath.wstring().c_str());
        openArgs[2].vt = VT_I4;
        openArgs[2].lVal = -1; // ReadOnly = msoTrue
        openArgs[1].vt = VT_I4;
        openArgs[1].lVal = 0;  // Untitled = msoFalse
        openArgs[0].vt = VT_I4;
        openArgs[0].lVal = 0;  // WithWindow = msoFalse

        ScopedVariant openRes;
        const HRESULT hrOpen = dispatchInvokeByName(presentations.ptr, L"Open", DISPATCH_METHOD, openArgs, 4, &openRes.v);
        for (auto& a : openArgs) VariantClear(&a);

        bool converted = false;
        if (SUCCEEDED(hrOpen) && openRes.v.vt == VT_DISPATCH && openRes.v.pdispVal) {
            openRes.v.pdispVal->AddRef();
            ScopedDispatch pres(openRes.v.pdispVal);

            // 方案 1: SaveAs(FileName, 32 /* ppSaveAsPDF */) — 兼容 PowerPoint 与 WPS KWPP
            VARIANT saveArgs[2]{};
            VariantInit(&saveArgs[0]);
            VariantInit(&saveArgs[1]);
            saveArgs[1].vt = VT_BSTR;
            saveArgs[1].bstrVal = SysAllocString(tempPdfPath.wstring().c_str());
            saveArgs[0].vt = VT_I4;
            saveArgs[0].lVal = 32; // ppSaveAsPDF
            HRESULT hrExport = dispatchInvokeByName(pres.ptr, L"SaveAs", DISPATCH_METHOD, saveArgs, 2);
            VariantClear(&saveArgs[0]);
            VariantClear(&saveArgs[1]);

            // 方案 2: 回退 ExportAsFixedFormat(Path, 2 /* ppFixedFormatTypePDF */)
            if (FAILED(hrExport) || !isValidCachedPdfFile(tempPdfPath)) {
                VARIANT expArgs[2]{};
                VariantInit(&expArgs[0]);
                VariantInit(&expArgs[1]);
                expArgs[1].vt = VT_BSTR;
                expArgs[1].bstrVal = SysAllocString(tempPdfPath.wstring().c_str());
                expArgs[0].vt = VT_I4;
                expArgs[0].lVal = 2; // ppFixedFormatTypePDF
                hrExport = dispatchInvokeByName(pres.ptr, L"ExportAsFixedFormat", DISPATCH_METHOD, expArgs, 2);
                VariantClear(&expArgs[0]);
                VariantClear(&expArgs[1]);
            }

            converted = SUCCEEDED(hrExport) && isValidCachedPdfFile(tempPdfPath);
            (void)dispatchInvokeByName(pres.ptr, L"Close", DISPATCH_METHOD, nullptr, 0);
        }

        // 仅在由本 Worker 新建实例且无其他文档打开时才退出，绝不误关用户正在编辑的 PPT/WPS 窗口
        if (!reused) {
            const long remainCount = dispatchGetLongProperty(presentations.ptr, L"Count", 0);
            if (remainCount <= 0) {
                (void)dispatchInvokeByName(app.ptr, L"Quit", DISPATCH_METHOD, nullptr, 0);
            }
        }

        if (converted) {
            outEngineName = cand.engineName;
            return true;
        }
    }
    return false;
}

bool convertWordDocumentViaCom(
    const std::filesystem::path& inputCopyPath,
    const std::filesystem::path& tempPdfPath,
    std::string& outEngineName) {
    struct ProgCandidate { const wchar_t* progId; const char* engineName; };
    static constexpr ProgCandidate kCandidates[] = {
        {L"Word.Application", "Word"},
        {L"KWPS.Application", "WPS"},
    };

    for (const auto& cand : kCandidates) {
        ScopedDispatch app;
        bool reused = false;
        if (!createOrAttachComApplication(cand.progId, app, reused)) continue;

        if (!reused) {
            dispatchTryPutBool(app.ptr, L"Visible", false);
            dispatchTryPutLong(app.ptr, L"DisplayAlerts", 0 /* wdAlertsNone */);
        }

        ScopedDispatch documents;
        if (!dispatchGetObjectProperty(app.ptr, L"Documents", documents)) {
            if (!reused) (void)dispatchInvokeByName(app.ptr, L"Quit", DISPATCH_METHOD, nullptr, 0);
            continue;
        }

        // Documents.Open(FileName, ConfirmConversions=false, ReadOnly=true, AddToRecentFiles=false, PasswordDocument="")
        VARIANT openArgs[5]{};
        for (auto& a : openArgs) VariantInit(&a);
        openArgs[4].vt = VT_BSTR;
        openArgs[4].bstrVal = SysAllocString(inputCopyPath.wstring().c_str());
        openArgs[3].vt = VT_BOOL;
        openArgs[3].boolVal = VARIANT_FALSE; // ConfirmConversions
        openArgs[2].vt = VT_BOOL;
        openArgs[2].boolVal = VARIANT_TRUE;  // ReadOnly
        openArgs[1].vt = VT_BOOL;
        openArgs[1].boolVal = VARIANT_FALSE; // AddToRecentFiles
        openArgs[0].vt = VT_BSTR;
        openArgs[0].bstrVal = SysAllocString(L""); // PasswordDocument (防密码弹窗卡死)

        ScopedVariant openRes;
        const HRESULT hrOpen = dispatchInvokeByName(documents.ptr, L"Open", DISPATCH_METHOD, openArgs, 5, &openRes.v);
        for (auto& a : openArgs) VariantClear(&a);

        bool converted = false;
        if (SUCCEEDED(hrOpen) && openRes.v.vt == VT_DISPATCH && openRes.v.pdispVal) {
            openRes.v.pdispVal->AddRef();
            ScopedDispatch doc(openRes.v.pdispVal);

            // 方案 1: ExportAsFixedFormat(OutputFileName, 17 /* wdExportFormatPDF */)
            VARIANT expArgs[2]{};
            VariantInit(&expArgs[0]);
            VariantInit(&expArgs[1]);
            expArgs[1].vt = VT_BSTR;
            expArgs[1].bstrVal = SysAllocString(tempPdfPath.wstring().c_str());
            expArgs[0].vt = VT_I4;
            expArgs[0].lVal = 17; // wdExportFormatPDF
            HRESULT hrExport = dispatchInvokeByName(doc.ptr, L"ExportAsFixedFormat", DISPATCH_METHOD, expArgs, 2);
            VariantClear(&expArgs[0]);
            VariantClear(&expArgs[1]);

            // 方案 2: SaveAs2 / SaveAs (17 /* wdFormatPDF */)
            if (FAILED(hrExport) || !isValidCachedPdfFile(tempPdfPath)) {
                VARIANT saveArgs[2]{};
                VariantInit(&saveArgs[0]);
                VariantInit(&saveArgs[1]);
                saveArgs[1].vt = VT_BSTR;
                saveArgs[1].bstrVal = SysAllocString(tempPdfPath.wstring().c_str());
                saveArgs[0].vt = VT_I4;
                saveArgs[0].lVal = 17; // wdFormatPDF
                hrExport = dispatchInvokeByName(doc.ptr, L"SaveAs2", DISPATCH_METHOD, saveArgs, 2);
                if (FAILED(hrExport) || !isValidCachedPdfFile(tempPdfPath)) {
                    hrExport = dispatchInvokeByName(doc.ptr, L"SaveAs", DISPATCH_METHOD, saveArgs, 2);
                }
                VariantClear(&saveArgs[0]);
                VariantClear(&saveArgs[1]);
            }

            converted = SUCCEEDED(hrExport) && isValidCachedPdfFile(tempPdfPath);

            VARIANT closeArg{};
            VariantInit(&closeArg);
            closeArg.vt = VT_I4;
            closeArg.lVal = 0; // wdDoNotSaveChanges
            (void)dispatchInvokeByName(doc.ptr, L"Close", DISPATCH_METHOD, &closeArg, 1);
            VariantClear(&closeArg);
        }

        if (!reused) {
            const long remainCount = dispatchGetLongProperty(documents.ptr, L"Count", 0);
            if (remainCount <= 0) {
                VARIANT quitArg{};
                VariantInit(&quitArg);
                quitArg.vt = VT_I4;
                quitArg.lVal = 0; // wdDoNotSaveChanges
                (void)dispatchInvokeByName(app.ptr, L"Quit", DISPATCH_METHOD, &quitArg, 1);
                VariantClear(&quitArg);
            }
        }

        if (converted) {
            outEngineName = cand.engineName;
            return true;
        }
    }
    return false;
}

bool atomicMovePdfToCacheTarget(const std::filesystem::path& srcPdf, const std::filesystem::path& targetPdf) {
    std::error_code ec;
    const std::filesystem::path parent = targetPdf.parent_path();
    if (!parent.empty()) {
        std::filesystem::create_directories(parent, ec);
    }

    // 同卷直接原子移动；跨盘先复制到目标目录同卷 .tmp 再原子替换，确保绝不留下半截损坏 PDF
    if (MoveFileExW(srcPdf.wstring().c_str(), targetPdf.wstring().c_str(),
                    MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)) {
        return true;
    }

    const std::filesystem::path sameVolTmp =
        parent / (targetPdf.filename().wstring() + L".tmp." + std::to_wstring(GetCurrentProcessId()));
    if (!CopyFileW(srcPdf.wstring().c_str(), sameVolTmp.wstring().c_str(), FALSE)) {
        return false;
    }
    if (!MoveFileExW(sameVolTmp.wstring().c_str(), targetPdf.wstring().c_str(),
                     MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)) {
        DeleteFileW(sameVolTmp.wstring().c_str());
        return false;
    }
    DeleteFileW(srcPdf.wstring().c_str());
    return true;
}

void writeWorkerResultJson(
    const std::filesystem::path& outJsonPath,
    bool ok,
    bool unsupportedNoEngine,
    bool encrypted,
    bool timedOut,
    const std::string& engineName,
    const std::string& error) {
    if (outJsonPath.empty()) return;
    const nlohmann::json j = {
        {"ok", ok},
        {"unsupportedNoEngine", unsupportedNoEngine},
        {"encrypted", encrypted},
        {"timedOut", timedOut},
        {"engineName", engineName},
        {"error", error}
    };
    (void)tools3000::core::WinUtils::atomicWriteFileWithFlush(outJsonPath.wstring(), j.dump());
}

void cleanupSandboxWorkDir(const std::filesystem::path& workDir) noexcept {
    if (workDir.empty()) return;
    std::error_code ec;
    for (const auto& entry : std::filesystem::recursive_directory_iterator(workDir, ec)) {
        SetFileAttributesW(entry.path().wstring().c_str(), FILE_ATTRIBUTE_NORMAL);
    }
    std::filesystem::remove_all(workDir, ec);
}

bool hasAnyEngineForExtension(std::string_view lowerExt) {
    if (!findLibreOfficeSofficeExe().empty()) return true;
    if (isPresentationExtension(lowerExt)) {
        return hasRegisteredComProgId(L"PowerPoint.Application") ||
               hasRegisteredComProgId(L"KWPP.Application") ||
               hasRegisteredComProgId(L"KWPS.Application");
    }
    if (isWordDocumentExtension(lowerExt)) {
        return hasRegisteredComProgId(L"Word.Application") ||
               hasRegisteredComProgId(L"KWPS.Application");
    }
    return false;
}

} // namespace

bool isOfficePdfConvertibleExtension(std::string_view lowerExtNoDot) noexcept {
    return isPresentationExtension(lowerExtNoDot) || isWordDocumentExtension(lowerExtNoDot);
}

std::string detectAvailableOfficePdfEngineName() {
    static std::once_flag s_once;
    static std::string s_cachedEngine;
    std::call_once(s_once, []() {
        if (!findLibreOfficeSofficeExe().empty()) {
            s_cachedEngine = "LibreOffice";
            return;
        }
        if (hasRegisteredComProgId(L"PowerPoint.Application")) {
            s_cachedEngine = "PowerPoint";
            return;
        }
        if (hasRegisteredComProgId(L"KWPP.Application") || hasRegisteredComProgId(L"KWPS.Application")) {
            s_cachedEngine = "WPS";
            return;
        }
        if (hasRegisteredComProgId(L"Word.Application")) {
            s_cachedEngine = "Word";
            return;
        }
        s_cachedEngine.clear();
    });
    return s_cachedEngine;
}

std::string computeOfficePdfCacheKey(
    const std::wstring& normalizedLowerPath,
    uint64_t fileSize,
    uint64_t lastWriteTimeTicks) {
    const std::string payload =
        tools3000::core::WinUtils::wstringToUtf8(normalizedLowerPath) + "|" +
        std::to_string(fileSize) + "|" +
        std::to_string(lastWriteTimeTicks);
    return sha256HexUtf8(payload);
}

std::filesystem::path getOfficePdfCacheDirectory() {
    return tools3000::core::WinUtils::getAppDataDirectory() / L"cache" / L"ql_office_pdf";
}

void pruneOfficePdfCacheDirectory(
    const std::filesystem::path& cacheDir,
    size_t maxFiles,
    uint64_t maxTotalBytes) {
    std::error_code ec;
    if (cacheDir.empty() || !std::filesystem::exists(cacheDir, ec)) return;

    struct CachedPdfEntry {
        std::filesystem::path path;
        uint64_t size = 0;
        uint64_t writeTicks = 0;
    };
    std::vector<CachedPdfEntry> pdfs;
    uint64_t totalBytes = 0;

    for (const auto& entry : std::filesystem::directory_iterator(cacheDir, ec)) {
        if (!entry.is_regular_file(ec)) continue;
        const std::wstring ext = tools3000::core::WinUtils::toLower(entry.path().extension().wstring());
        if (ext != L".pdf") continue;

        WIN32_FILE_ATTRIBUTE_DATA fad{};
        if (!GetFileAttributesExW(entry.path().wstring().c_str(), GetFileExInfoStandard, &fad)) continue;
        const uint64_t sz = (static_cast<uint64_t>(fad.nFileSizeHigh) << 32) | fad.nFileSizeLow;
        const uint64_t ticks =
            (static_cast<uint64_t>(fad.ftLastWriteTime.dwHighDateTime) << 32) | fad.ftLastWriteTime.dwLowDateTime;
        pdfs.push_back({entry.path(), sz, ticks});
        totalBytes += sz;
    }

    if (pdfs.size() <= maxFiles && totalBytes <= maxTotalBytes) {
        return;
    }

    // 按修改时间降序排列（最新在前，最旧在末尾优先淘汰）
    std::sort(pdfs.begin(), pdfs.end(), [](const CachedPdfEntry& a, const CachedPdfEntry& b) {
        if (a.writeTicks != b.writeTicks) return a.writeTicks > b.writeTicks;
        return a.path.wstring() > b.path.wstring();
    });

    while (!pdfs.empty() && (pdfs.size() > maxFiles || totalBytes > maxTotalBytes)) {
        const auto victim = std::move(pdfs.back());
        pdfs.pop_back();
        if (std::filesystem::remove(victim.path, ec) || !std::filesystem::exists(victim.path, ec)) {
            totalBytes = (totalBytes >= victim.size) ? (totalBytes - victim.size) : 0;
        }
    }
}

void cancelPendingOfficePdfConversions() noexcept {
    g_officePdfCancelGen.fetch_add(1, std::memory_order_acq_rel);
}

OfficePdfConvertResult convertOfficeFileToCachedPdf(
    const std::wstring& filePath,
    uint32_t timeoutMs) {
    OfficePdfConvertResult res;
    const uint64_t myCancelGen = g_officePdfCancelGen.load(std::memory_order_acquire);
    if (filePath.empty()) {
        res.error = "empty_path";
        return res;
    }

    const std::string lowerExt = extractLowerExtNoDot(filePath);
    if (!isOfficePdfConvertibleExtension(lowerExt)) {
        res.error = "unsupported_extension";
        return res;
    }

    const auto probe = tools3000::common::safe_path::probePathSafe(filePath);
    if (probe.isCloudPlaceholder) {
        res.error = "cloud_placeholder";
        return res;
    }
    if (probe.isNetworkFailure()) {
        res.timedOut = true;
        res.error = "network_unavailable";
        return res;
    }
    if (!probe.isAccessibleFile()) {
        res.error = "file_not_found";
        return res;
    }
    const std::wstring& effectivePath = probe.resolvedPath;

    const uint64_t fileSize = probe.fileSize;
    const uint64_t writeTicks =
        (static_cast<uint64_t>(probe.lastWriteTime.dwHighDateTime) << 32) | probe.lastWriteTime.dwLowDateTime;
    if (fileSize == 0 || fileSize > kMaxConvertibleOfficeBytes) {
        res.error = "file_size_out_of_range";
        return res;
    }

    const std::wstring normLower = normalizeCanonicalLowerPath(effectivePath);
    const std::string cacheKey = computeOfficePdfCacheKey(normLower, fileSize, writeTicks);
    const std::filesystem::path cacheDir = getOfficePdfCacheDirectory();
    std::error_code ec;
    std::filesystem::create_directories(cacheDir, ec);

    const std::filesystem::path cachedPdfPath =
        cacheDir / (tools3000::core::WinUtils::utf8ToWstring(cacheKey) + L".pdf");
    if (isValidCachedPdfFile(cachedPdfPath)) {
        touchFileModifiedTimeNow(cachedPdfPath);
        res.ok = true;
        res.fromCache = true;
        res.engineName = "cache";
        res.pdfPath = cachedPdfPath.wstring();
        return res;
    }

    if (!hasAnyEngineForExtension(lowerExt)) {
        res.unsupportedNoEngine = true;
        res.error = "no_office_pdf_engine";
        return res;
    }

    const std::filesystem::path exePath = tools3000::core::WinUtils::getExePath();
    if (exePath.empty() || !fileExistsRegular(exePath.wstring())) {
        res.error = "worker_executable_missing";
        return res;
    }

    static std::atomic<uint32_t> s_jobSeq{1};
    const uint32_t seq = s_jobSeq.fetch_add(1, std::memory_order_relaxed);
    const std::filesystem::path jobsDir = std::filesystem::temp_directory_path(ec) / L"Tools3000_OfficePdfJobs";
    std::filesystem::create_directories(jobsDir, ec);
    const std::wstring stem =
        L"job_" + std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(seq) + L"_" + std::to_wstring(GetTickCount64());
    const std::filesystem::path jobJsonPath = jobsDir / (stem + L".job.json");
    const std::filesystem::path outJsonPath = jobsDir / (stem + L".out.json");

    const uint32_t clampedTimeout = std::clamp(timeoutMs, 3000u, 60000u);
    const nlohmann::json job = {
        {"sourcePath", tools3000::core::WinUtils::wstringToUtf8(effectivePath)},
        {"ext", lowerExt},
        {"targetPdfPath", tools3000::core::WinUtils::pathToUtf8(cachedPdfPath)},
        {"resultJsonPath", tools3000::core::WinUtils::pathToUtf8(outJsonPath)},
        {"timeoutMs", clampedTimeout}
    };
    if (!tools3000::core::WinUtils::atomicWriteFileWithFlush(jobJsonPath.wstring(), job.dump())) {
        res.error = "failed_write_job_json";
        return res;
    }

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    PROCESS_INFORMATION pi{};

    std::wstring cmdLine =
        L"\"" + exePath.wstring() + L"\" --worker=office-pdf --job=\"" + jobJsonPath.wstring() + L"\"";
    if (!CreateProcessW(
            exePath.wstring().c_str(),
            cmdLine.data(),
            nullptr,
            nullptr,
            FALSE,
            CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS,
            nullptr,
            exePath.parent_path().wstring().c_str(),
            &si,
            &pi)) {
        const DWORD err = GetLastError();
        std::filesystem::remove(jobJsonPath, ec);
        res.error = "spawn_worker_failed_" + std::to_string(err);
        LOG_WARN("QuickLookOfficePdf: failed to spawn isolated worker, err={}", err);
        return res;
    }

    tools3000::core::WinUtils::assignProcessToCurrentJob(pi.hProcess);
    CloseHandle(pi.hThread);

    const uint64_t waitStartTick = GetTickCount64();
    DWORD waitRes = WAIT_TIMEOUT;
    bool cancelled = false;
    while (true) {
        if (g_officePdfCancelGen.load(std::memory_order_acquire) != myCancelGen) {
            cancelled = true;
            break;
        }
        const uint64_t elapsed = GetTickCount64() - waitStartTick;
        if (elapsed >= clampedTimeout) {
            waitRes = WAIT_TIMEOUT;
            break;
        }
        const DWORD remaining = static_cast<DWORD>(clampedTimeout - elapsed);
        const DWORD sliceMs = remaining < 50u ? remaining : 50u;
        waitRes = WaitForSingleObject(pi.hProcess, sliceMs);
        if (waitRes != WAIT_TIMEOUT) {
            break;
        }
    }
    if (cancelled) {
        TerminateProcess(pi.hProcess, 1);
        WaitForSingleObject(pi.hProcess, 300);
        CloseHandle(pi.hProcess);
        std::filesystem::remove(jobJsonPath, ec);
        std::filesystem::remove(outJsonPath, ec);
        res.error = "cancelled";
        return res;
    }
    if (waitRes == WAIT_TIMEOUT) {
        TerminateProcess(pi.hProcess, 1);
        WaitForSingleObject(pi.hProcess, 1500);
        CloseHandle(pi.hProcess);
        std::filesystem::remove(jobJsonPath, ec);
        std::filesystem::remove(outJsonPath, ec);
        res.timedOut = true;
        res.error = "worker_timeout";
        LOG_WARN("QuickLookOfficePdf: isolated worker timed out after {} ms", clampedTimeout);
        return res;
    }
    CloseHandle(pi.hProcess);

    std::ifstream outStream(outJsonPath, std::ios::binary);
    if (outStream) {
        try {
            const nlohmann::json outJson = nlohmann::json::parse(outStream);
            res.unsupportedNoEngine = outJson.value("unsupportedNoEngine", false);
            res.encrypted = outJson.value("encrypted", false);
            res.timedOut = outJson.value("timedOut", false);
            res.engineName = outJson.value("engineName", std::string{});
            res.error = outJson.value("error", std::string{});
            if (outJson.value("ok", false) && isValidCachedPdfFile(cachedPdfPath)) {
                res.ok = true;
                res.pdfPath = cachedPdfPath.wstring();
            }
        } catch (...) {
            res.error = "invalid_worker_result_json";
        }
    } else if (isValidCachedPdfFile(cachedPdfPath)) {
        res.ok = true;
        res.pdfPath = cachedPdfPath.wstring();
    } else {
        res.error = "worker_no_output";
    }

    std::filesystem::remove(jobJsonPath, ec);
    std::filesystem::remove(outJsonPath, ec);

    if (res.ok) {
        pruneOfficePdfCacheDirectory(cacheDir, kDefaultCacheMaxFiles, kDefaultCacheMaxBytes);
    }
    return res;
}

int runQuickLookOfficePdfWorker(const std::filesystem::path& jobJsonPath) {
    SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);

    std::ifstream in(jobJsonPath, std::ios::binary);
    if (!in) {
        LOG_WARN("QuickLookOfficePdf: worker failed to open job json");
        return 1;
    }

    nlohmann::json job;
    try {
        job = nlohmann::json::parse(in);
    } catch (...) {
        LOG_WARN("QuickLookOfficePdf: worker failed to parse job json");
        return 1;
    }
    in.close();

    const std::wstring sourcePath = tools3000::core::WinUtils::utf8ToWstring(job.value("sourcePath", std::string{}));
    const std::string ext = tools3000::core::WinUtils::toLower(job.value("ext", std::string{}));
    const std::filesystem::path targetPdfPath =
        tools3000::core::WinUtils::utf8ToPath(job.value("targetPdfPath", std::string{}));
    const std::filesystem::path resultJsonPath =
        tools3000::core::WinUtils::utf8ToPath(job.value("resultJsonPath", std::string{}));
    const uint32_t timeoutMs = std::clamp(job.value("timeoutMs", 15000u), 3000u, 60000u);

    if (sourcePath.empty() || targetPdfPath.empty() || !isOfficePdfConvertibleExtension(ext)) {
        writeWorkerResultJson(resultJsonPath, false, false, false, false, "", "invalid_job_arguments");
        return 1;
    }

    const auto probe = tools3000::common::safe_path::probePathSafe(sourcePath);
    if (probe.isCloudPlaceholder) {
        writeWorkerResultJson(resultJsonPath, false, false, false, false, "", "cloud_placeholder");
        return 1;
    }
    if (probe.isNetworkFailure()) {
        writeWorkerResultJson(resultJsonPath, false, false, false, true, "", "network_unavailable");
        return 1;
    }
    if (!probe.isAccessibleFile()) {
        writeWorkerResultJson(resultJsonPath, false, false, false, false, "", "file_not_found");
        return 1;
    }
    const std::wstring& effectiveSourcePath = probe.resolvedPath;

    std::error_code ec;
    const std::filesystem::path workDir =
        std::filesystem::temp_directory_path(ec) /
        (L"Tools3000_OfficePdfWork_" + std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(GetTickCount64()));
    std::filesystem::create_directories(workDir, ec);

    const std::filesystem::path inputCopyPath =
        workDir / (L"input." + tools3000::core::WinUtils::utf8ToWstring(ext));
    std::vector<uint8_t> headerProbe;
    if (!copyFileZeroLockReadOnly(effectiveSourcePath, inputCopyPath, kMaxConvertibleOfficeBytes, headerProbe)) {
        cleanupSandboxWorkDir(workDir);
        writeWorkerResultJson(resultJsonPath, false, false, false, false, "", "copy_source_failed");
        return 1;
    }

    if (probeOfficeFileEncrypted(headerProbe)) {
        cleanupSandboxWorkDir(workDir);
        writeWorkerResultJson(resultJsonPath, false, false, true, false, "", "encrypted_office_file");
        return 0;
    }

    std::filesystem::path generatedPdfPath;
    std::string usedEngine;
    bool timedOut = false;
    bool anyEngineAvailable = false;

    // 1. 优先尝试 LibreOffice 无头转换（完全独立 UserInstallation，无弹窗、跨格式高保真）
    const std::wstring sofficeExe = findLibreOfficeSofficeExe();
    if (!sofficeExe.empty()) {
        anyEngineAvailable = true;
        const uint32_t loBudget = (timeoutMs > 2000u) ? (timeoutMs - 1500u) : timeoutMs;
        if (convertViaLibreOffice(sofficeExe, inputCopyPath, workDir, loBudget, generatedPdfPath, timedOut)) {
            usedEngine = "LibreOffice";
        }
    }

    // 2. 无 LibreOffice 或转换未成功且未超时时，回退至受 SEH 保护的延迟绑定 COM 自动化
    if (generatedPdfPath.empty() && !timedOut) {
        const HRESULT comHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        const bool needUninit = SUCCEEDED(comHr);
        const std::filesystem::path comTempPdf = workDir / L"com_output.pdf";

        if (isPresentationExtension(ext)) {
            if (hasRegisteredComProgId(L"PowerPoint.Application") ||
                hasRegisteredComProgId(L"KWPP.Application") ||
                hasRegisteredComProgId(L"KWPS.Application")) {
                anyEngineAvailable = true;
                if (convertPresentationViaCom(inputCopyPath, comTempPdf, usedEngine)) {
                    generatedPdfPath = comTempPdf;
                }
            }
        } else if (isWordDocumentExtension(ext)) {
            if (hasRegisteredComProgId(L"Word.Application") || hasRegisteredComProgId(L"KWPS.Application")) {
                anyEngineAvailable = true;
                if (convertWordDocumentViaCom(inputCopyPath, comTempPdf, usedEngine)) {
                    generatedPdfPath = comTempPdf;
                }
            }
        }

        if (needUninit) {
            CoUninitialize();
        }
    }

    bool finalOk = false;
    std::string finalError;
    if (!generatedPdfPath.empty() && isValidCachedPdfFile(generatedPdfPath)) {
        if (atomicMovePdfToCacheTarget(generatedPdfPath, targetPdfPath)) {
            finalOk = true;
            LOG_INFO("QuickLookOfficePdf: converted ext={} via engine={}", ext, usedEngine);
        } else {
            finalError = "atomic_move_failed";
            LOG_WARN("QuickLookOfficePdf: atomic move to cache target failed");
        }
    } else if (timedOut) {
        finalError = "conversion_timed_out";
    } else if (!anyEngineAvailable) {
        finalError = "no_office_pdf_engine";
    } else {
        finalError = "conversion_failed";
    }

    cleanupSandboxWorkDir(workDir);
    writeWorkerResultJson(
        resultJsonPath,
        finalOk,
        !anyEngineAvailable && !finalOk,
        false,
        timedOut,
        usedEngine,
        finalError);
    return finalOk ? 0 : 1;
}

} // namespace tools3000::ui
