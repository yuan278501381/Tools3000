#include "ui/QuickLookWindow.h"
#include "common/SafePathProbe.h"
#include "core/i18n/UiI18n.h"
#include "core/stats/StatsManager.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/OutOfProcessShellWorker.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "core/utils/TextFilePreviewDecoder.h"
#include "core/utils/OfficeAndPdfPreview.h"
#include "core/utils/DesignAndCadPreview.h"
#include "core/utils/ArchivePreview.h"
#include "core/utils/FontPreview.h"
#include "ui/NativeUiHostClient.h"
#include "ui/QuickLookNavigation.h"
#include "ui/QuickLookExplorerSync.h"
#include "ui/QuickLookLayout.h"
#include "ui/QuickLookOfficePdfWorker.h"
#include "ui/QuickLookVideoHost.h"
#include <wrl/client.h>
#include <shellapi.h>
#include <shlobj.h>
#include <shobjidl.h>
#include <propsys.h>
#include <propkey.h>
#include <propvarutil.h>
#include <wincodec.h>
#include <winver.h>
#include <wincrypt.h>
#include <nlohmann/json.hpp>
#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <iomanip>
#include <mutex>
#include <sstream>
#include <stop_token>
#include <unordered_map>
#include <vector>

using namespace Microsoft::WRL;
using json = nlohmann::json;

namespace tools3000::ui {

static constexpr size_t kMaxTextPreviewBytes = 256 * 1024; // 256 KB 默认极速文本预览上限

namespace {

bool isQuickLookEnglishLocale() {
    return !tools3000::core::isUiLanguageChinese();
}

bool isQuickLookDarkTheme() {
    return tools3000::core::NativeThemePalette::isEffectiveDarkMode();
}

std::string formatFileSize(uintmax_t bytes) {
    if (bytes < 1024) return std::to_string(bytes) + " B";
    double kb = bytes / 1024.0;
    if (kb < 1024.0) {
        std::ostringstream ss;
        ss << std::fixed << std::setprecision(1) << kb << " KB";
        return ss.str();
    }
    double mb = kb / 1024.0;
    if (mb < 1024.0) {
        std::ostringstream ss;
        ss << std::fixed << std::setprecision(1) << mb << " MB";
        return ss.str();
    }
    double gb = mb / 1024.0;
    std::ostringstream ss;
    ss << std::fixed << std::setprecision(2) << gb << " GB";
    return ss.str();
}

std::string formatWin32FileTime(FILETIME ft) {
    if (ft.dwLowDateTime == 0 && ft.dwHighDateTime == 0) return "-";
    FILETIME localFt{};
    SYSTEMTIME st{};
    if (!FileTimeToLocalFileTime(&ft, &localFt) || !FileTimeToSystemTime(&localFt, &st)) {
        return "-";
    }
    char buf[64]{};
    std::snprintf(buf, sizeof(buf), "%04u-%02u-%02u %02u:%02u:%02u",
                  static_cast<unsigned>(st.wYear),
                  static_cast<unsigned>(st.wMonth),
                  static_cast<unsigned>(st.wDay),
                  static_cast<unsigned>(st.wHour),
                  static_cast<unsigned>(st.wMinute),
                  static_cast<unsigned>(st.wSecond));
    return buf;
}

std::string formatTimePoint(std::filesystem::file_time_type ftime) {
    try {
        auto sctp = std::chrono::time_point_cast<std::chrono::system_clock::duration>(
            ftime - std::filesystem::file_time_type::clock::now() + std::chrono::system_clock::now());
        std::time_t cftime = std::chrono::system_clock::to_time_t(sctp);
        std::tm tm{};
        localtime_s(&tm, &cftime);
        char buf[64] = {0};
        std::strftime(buf, sizeof(buf), "%Y-%m-%d %H:%M:%S", &tm);
        return buf;
    } catch (...) {
        return "-";
    }
}

std::string extractLowerExtUtf8(const std::filesystem::path& p, bool isDir) {
    if (isDir) return {};
    std::string ext = tools3000::core::WinUtils::toLower(
        tools3000::core::WinUtils::wstringToUtf8(p.extension().wstring()));
    if (!ext.empty() && ext[0] == '.') {
        ext.erase(0, 1);
    }
    return ext;
}

bool writeDataUriToTempImageFile(const std::string& dataUri, std::wstring& outTempPath) {
    outTempPath.clear();
    const size_t comma = dataUri.find(";base64,");
    if (dataUri.rfind("data:image/", 0) != 0 || comma == std::string::npos) {
        return false;
    }
    const std::string_view fmt(dataUri.data() + 11, comma - 11);
    const wchar_t* ext = L".png";
    if (fmt == "jpeg" || fmt == "jpg") ext = L".jpg";
    else if (fmt == "bmp") ext = L".bmp";
    else if (fmt == "webp") ext = L".webp";

    const char* b64Start = dataUri.data() + comma + 8;
    const DWORD b64Len = static_cast<DWORD>(dataUri.size() - (comma + 8));
    DWORD binLen = 0;
    if (!CryptStringToBinaryA(b64Start, b64Len, CRYPT_STRING_BASE64, nullptr, &binLen, nullptr, nullptr) ||
        binLen == 0 || binLen > 64ULL * 1024ULL * 1024ULL) {
        return false;
    }
    std::vector<uint8_t> decoded(binLen);
    if (!CryptStringToBinaryA(b64Start, b64Len, CRYPT_STRING_BASE64, decoded.data(), &binLen, nullptr, nullptr)) {
        return false;
    }
    decoded.resize(binLen);

    wchar_t tempDir[MAX_PATH] = {};
    if (GetTempPathW(MAX_PATH, tempDir) == 0) {
        return false;
    }
    wchar_t fileName[96] = {};
    std::swprintf(fileName, std::size(fileName), L"Tools3000_QLPin_%lu_%llu%ls",
                  GetCurrentProcessId(), static_cast<unsigned long long>(GetTickCount64()), ext);
    const std::filesystem::path fullTemp = std::filesystem::path(tempDir) / fileName;

    HANDLE hOut = CreateFileW(
        fullTemp.c_str(),
        GENERIC_WRITE,
        0,
        nullptr,
        CREATE_ALWAYS,
        FILE_ATTRIBUTE_TEMPORARY,
        nullptr);
    if (hOut == INVALID_HANDLE_VALUE) {
        return false;
    }
    DWORD written = 0;
    const BOOL ok = WriteFile(hOut, decoded.data(), static_cast<DWORD>(decoded.size()), &written, nullptr);
    CloseHandle(hOut);
    if (!ok || written != decoded.size()) {
        DeleteFileW(fullTemp.c_str());
        return false;
    }
    outTempPath = fullTemp.wstring();
    return true;
}

std::string encodeFloat32BufferBase64(const std::vector<float>& floats) {
    if (floats.empty()) return {};
    const auto* rawBytes = reinterpret_cast<const uint8_t*>(floats.data());
    const size_t byteLen = floats.size() * sizeof(float);
    DWORD b64Chars = 0;
    if (!CryptBinaryToStringA(
            rawBytes,
            static_cast<DWORD>(byteLen),
            CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF,
            nullptr,
            &b64Chars) || b64Chars == 0) {
        return {};
    }
    std::string out(b64Chars, '\0');
    DWORD written = b64Chars;
    if (!CryptBinaryToStringA(
            rawBytes,
            static_cast<DWORD>(byteLen),
            CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF,
            out.data(),
            &written)) {
        return {};
    }
    out.resize(written);
    while (!out.empty() && out.back() == '\0') {
        out.pop_back();
    }
    return out;
}

double roundCoordForJson(double v) noexcept {
    if (!std::isfinite(v)) return 0.0;
    return std::round(v * 1000.0) * 0.001;
}

bool isExtendedWicImageExt(const std::string& ext) {
    return ext == "heic" || ext == "heif" || ext == "tif" || ext == "tiff" ||
           ext == "tga" || ext == "dds" || ext == "jxl" ||
           ext == "dng" || ext == "cr2" || ext == "cr3" || ext == "nef" ||
           ext == "arw" || ext == "orf" || ext == "rw2" || ext == "raf";
}

bool isVideoNeedsProbeFallbackImmediately(const std::string& ext) {
    return ext == "avi" || ext == "wmv" || ext == "flv" || ext == "rmvb" ||
           ext == "vob" || ext == "asf" || ext == "ts" || ext == "m2ts" ||
           ext == "mts" || ext == "mpg" || ext == "mpeg" || ext == "3gp";
}

json runIsolatedMediaProbeWorker(const std::wstring& filePath, std::stop_token st) {
    const std::filesystem::path exePath = tools3000::core::WinUtils::getExePath();
    if (exePath.empty()) return json::object();

    std::error_code ec;
    const std::filesystem::path tempDir = std::filesystem::temp_directory_path(ec) / L"Tools3000_MediaProbe";
    std::filesystem::create_directories(tempDir, ec);
    const std::wstring suffix = std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(GetTickCount64());
    const std::filesystem::path jobPath = tempDir / (L"job_" + suffix + L".json");
    const std::filesystem::path outPath = tempDir / (L"out_" + suffix + L".json");

    struct CleanupFiles {
        std::filesystem::path a;
        std::filesystem::path b;
        ~CleanupFiles() {
            std::error_code e;
            std::filesystem::remove(a, e);
            std::filesystem::remove(b, e);
        }
    } cleanup{jobPath, outPath};

    const json jobJson = {
        {"inputPath", tools3000::core::WinUtils::pathToUtf8(std::filesystem::path(filePath))},
        {"outputPath", tools3000::core::WinUtils::pathToUtf8(outPath)},
        {"maxFrames", 5},
        {"maxThumbWidth", 420}
    };
    if (!tools3000::core::WinUtils::atomicWriteFileWithFlush(jobPath.wstring(), jobJson.dump())) {
        return json::object();
    }

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    PROCESS_INFORMATION pi{};
    std::wstring cmdLine = L"\"" + exePath.wstring() + L"\" --worker=media-probe --job=\"" + jobPath.wstring() + L"\"";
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
        return json::object();
    }
    tools3000::core::WinUtils::assignProcessToCurrentJob(pi.hProcess);

    const ULONGLONG deadline = GetTickCount64() + 5000;
    while (GetTickCount64() < deadline) {
        if (st.stop_requested()) {
            TerminateProcess(pi.hProcess, 1);
            break;
        }
        if (WaitForSingleObject(pi.hProcess, 40) == WAIT_OBJECT_0) {
            break;
        }
    }
    if (WaitForSingleObject(pi.hProcess, 0) != WAIT_OBJECT_0) {
        TerminateProcess(pi.hProcess, 1);
    }
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);

    if (st.stop_requested() || !std::filesystem::is_regular_file(outPath, ec)) {
        return json::object();
    }
    std::ifstream ifs(outPath, std::ios::binary);
    if (!ifs) return json::object();
    json parsed = json::parse(ifs, nullptr, false);
    return parsed.is_object() ? parsed : json::object();
}

std::string detectFileTypeByExtension(const std::filesystem::path& p, bool isDir) {
    if (isDir) return "folder";
    const std::string ext = extractLowerExtUtf8(p, false);

    if (ext == "md" || ext == "markdown" || ext == "mdown" || ext == "mkd") return "markdown";
    if (ext == "html" || ext == "htm" || ext == "xhtml") return "html";
    if (ext == "csv" || ext == "tsv") return "csv";
    if (ext == "xlsx" || ext == "xlsm") return "spreadsheet";
    if (ext == "docx" || ext == "docm") return "document";
    if (ext == "pptx" || ext == "pptm" || ext == "ppsx") return "presentation";
    if (ext == "doc" || ext == "xls" || ext == "ppt" || ext == "rtf" ||
        ext == "wps" || ext == "et" || ext == "dps") return "office_legacy";
    if (ext == "png" || ext == "jpg" || ext == "jpeg" || ext == "jfif" || ext == "webp" ||
        ext == "gif" || ext == "bmp" || ext == "svg" || ext == "ico" || ext == "cur" ||
        ext == "avif" || ext == "apng" || isExtendedWicImageExt(ext)) {
        return "image";
    }
    if (ext == "psd" || ext == "psb") return "psd";
    if (ext == "cdr") return "cdr";
    if (ext == "ai" || ext == "eps") return "vector_design";
    if (ext == "dwg" || ext == "dwt" || ext == "dws" ||
        ext == "dwf" || ext == "dwfx" ||
        ext == "sldprt" || ext == "sldasm" || ext == "slddrw" || ext == "skp") return "cad_snapshot";
    if (ext == "dxf") return "cad_dxf";
    if (ext == "stl" || ext == "obj") return "model_3d";
    if (ext == "mp4" || ext == "m4v" || ext == "webm" || ext == "mkv" || ext == "mov" ||
        ext == "avi" || ext == "wmv" || ext == "flv" || ext == "ts" || ext == "m2ts" ||
        ext == "mts" || ext == "mpg" || ext == "mpeg" || ext == "3gp" || ext == "ogv" ||
        ext == "rmvb" || ext == "vob" || ext == "asf") {
        return "video";
    }
    if (ext == "mp3" || ext == "wav" || ext == "ogg" || ext == "flac" || ext == "aac" || ext == "m4a") return "audio";
    if (ext == "pdf") return "pdf";
    if (ext == "zip" || ext == "jar" || ext == "apk" || ext == "whl" || ext == "nupkg" ||
        ext == "vsix" || ext == "xpi" || ext == "epub" || ext == "tar" || ext == "tgz" ||
        ext == "gz" || ext == "7z" || ext == "rar" || ext == "xz" || ext == "txz" ||
        ext == "bz2" || ext == "tbz2" || ext == "zst" || ext == "tzst") {
        return "archive";
    }
    if (ext == "ttf" || ext == "otf" || ext == "woff" || ext == "woff2" || ext == "ttc") {
        return "font";
    }
    if (ext == "json" || ext == "jsonc" || ext == "js" || ext == "mjs" || ext == "cjs" ||
        ext == "ts" || ext == "tsx" || ext == "jsx" || ext == "vue" || ext == "svelte" ||
        ext == "cpp" || ext == "cc" || ext == "cxx" || ext == "c" || ext == "h" || ext == "hpp" || ext == "inl" || ext == "cs" ||
        ext == "py" || ext == "rs" || ext == "go" || ext == "java" || ext == "kt" || ext == "lua" ||
        ext == "css" || ext == "scss" || ext == "less" ||
        ext == "xml" || ext == "xaml" || ext == "yaml" || ext == "yml" ||
        ext == "sql" || ext == "prc" || ext == "fnc" || ext == "trg" || ext == "ch" || ext == "pld" ||
        ext == "sh" || ext == "bash" || ext == "ps1" || ext == "psm1" || ext == "bat" || ext == "cmd" || ext == "vbs" ||
        ext == "toml" || ext == "ini" || ext == "cfg" || ext == "conf" || ext == "config" || ext == "reg" ||
        ext == "env" || ext == "log" || ext == "txt" ||
        ext == "cmake" || ext == "dockerfile" || ext == "gitignore" || ext == "diff" || ext == "patch") {
        return "code";
    }
    return "binary";
}

json generateFilePreviewPayload(const std::wstring& rawFilePath) {
    const auto probe = tools3000::common::safe_path::probePathSafe(rawFilePath);
    const std::wstring& filePath = probe.resolvedPath.empty() ? rawFilePath : probe.resolvedPath;
    const std::filesystem::path p(filePath);
    const bool isZh = !isQuickLookEnglishLocale();

    // 1. 网络超时 / 熔断短路：绝不阻塞窗口，直接展示友好元数据说明
    if (probe.isNetworkFailure()) {
        const std::string titleUtf8 = tools3000::core::WinUtils::wstringToUtf8(
            tools3000::core::trWCstrFor(isZh, L"网络路径当前不可达或响应超时", L"Network Path Unreachable or Timed Out"));
        const std::string bodyUtf8 = tools3000::core::WinUtils::wstringToUtf8(
            tools3000::core::trWCstrFor(isZh, L"目标网络共享当前离线或响应超时，已触发安全熔断以防止预览窗口卡死。请检查网络连接后重试。", L"The target network share is offline or timed out. Safe circuit-breaker protection stopped the read to keep QuickLook responsive. Please check your network connection and retry."));
        return {
            {"exists", true},
            {"loading", false},
            {"networkUnavailable", true},
            {"safeProbeStatus", probe.fromCircuitBreaker ? "circuit_open" : "network_timeout"},
            {"path", tools3000::core::WinUtils::wstringToUtf8(filePath)},
            {"name", tools3000::core::WinUtils::wstringToUtf8(p.filename().wstring())},
            {"extension", extractLowerExtUtf8(p, false)},
            {"type", "document"},
            {"isDirectory", false},
            {"size", 0},
            {"formattedSize", "-"},
            {"modified", "-"},
            {"content", "## " + titleUtf8 + "\n\n" + bodyUtf8}
        };
    }

    // 2. 云端按需占位文件（OneDrive / iCloud）：严禁打开文件读取内容（0 触发下载）
    if (probe.isCloudPlaceholder) {
        const std::string titleUtf8 = tools3000::core::WinUtils::wstringToUtf8(
            tools3000::core::trWCstrFor(isZh, L"云端按需文件（未下载到本地）", L"Cloud-Only File (Not Downloaded Locally)"));
        const std::string bodyUtf8 = tools3000::core::WinUtils::wstringToUtf8(
            tools3000::core::trWCstrFor(isZh, L"该文件当前仅保存在云端按需存储（OneDrive / iCloud）。为防止快速预览自动触发下载，已跳过内容读取。按 Enter 可使用默认程序下载并打开。", L"This file is currently stored online-only (OneDrive / iCloud). Content reading was skipped to avoid triggering an automatic download. Press Enter to download and open it with the default app."));
        const uintmax_t sizeBytes = static_cast<uintmax_t>(probe.fileSize);
        return {
            {"exists", true},
            {"loading", false},
            {"cloudPlaceholder", true},
            {"safeProbeStatus", "cloud_placeholder"},
            {"path", tools3000::core::WinUtils::wstringToUtf8(filePath)},
            {"name", tools3000::core::WinUtils::wstringToUtf8(p.filename().wstring())},
            {"extension", extractLowerExtUtf8(p, false)},
            {"type", "document"},
            {"isDirectory", false},
            {"size", sizeBytes},
            {"formattedSize", formatFileSize(sizeBytes)},
            {"modified", formatWin32FileTime(probe.lastWriteTime)},
            {"content", "## " + titleUtf8 + "\n\n" + bodyUtf8}
        };
    }

    if (!probe.isOk()) {
        return {
            {"exists", false},
            {"path", tools3000::core::WinUtils::wstringToUtf8(filePath)},
            {"error", "file not found"}
        };
    }

    std::error_code ec;
    const bool isDir = probe.isDirectory;
    std::string ext = extractLowerExtUtf8(p, isDir);
    std::string type = detectFileTypeByExtension(p, isDir);
    const uintmax_t sizeBytes = isDir ? 0 : static_cast<uintmax_t>(probe.fileSize);
    const std::string modifiedTime = formatWin32FileTime(probe.lastWriteTime);

    json payload = {
        {"exists", true},
        {"loading", false},
        {"path", tools3000::core::WinUtils::wstringToUtf8(filePath)},
        {"name", tools3000::core::WinUtils::wstringToUtf8(p.filename().wstring())},
        {"extension", ext},
        {"type", type},
        {"isDirectory", isDir},
        {"size", sizeBytes},
        {"formattedSize", isDir ? (isQuickLookEnglishLocale() ? "Folder" : "文件夹") : formatFileSize(sizeBytes)},
        {"modified", modifiedTime}
    };

    if (isDir) {
        json children = json::array();
        size_t count = 0;
        for (const auto& entry : std::filesystem::directory_iterator(p, std::filesystem::directory_options::skip_permission_denied, ec)) {
            if (count >= 50) break;
            bool childIsDir = entry.is_directory(ec);
            uintmax_t childSize = childIsDir ? 0 : entry.file_size(ec);
            children.push_back({
                {"name", tools3000::core::WinUtils::wstringToUtf8(entry.path().filename().wstring())},
                {"isDirectory", childIsDir},
                {"size", childSize},
                {"formattedSize", childIsDir ? "-" : formatFileSize(childSize)}
            });
            count++;
        }
        payload["folderChildren"] = children;
    } else if (type == "html") {
        auto decoded = tools3000::core::TextFilePreviewDecoder::readAndDecodeFile(filePath, sizeBytes);
        if (decoded.fileOpened) {
            if (decoded.isReadableText) {
                payload["encoding"] = decoded.encoding;
                payload["truncated"] = decoded.truncated;
                payload["content"] = std::move(decoded.utf8Text);
            } else {
                payload["type"] = "binary";
                payload["hexDump"] = std::move(decoded.hexDump);
            }
        }
    } else if (type == "csv") {
        auto decoded = tools3000::core::TextFilePreviewDecoder::readAndDecodeFile(filePath, sizeBytes);
        if (decoded.fileOpened) {
            if (decoded.isReadableText) {
                payload["encoding"] = decoded.encoding;
                payload["truncated"] = decoded.truncated;
                payload["csvDelimiter"] = (ext == "tsv") ? "\t" : ",";
                payload["content"] = std::move(decoded.utf8Text);
            } else {
                payload["type"] = "binary";
                payload["hexDump"] = std::move(decoded.hexDump);
            }
        }
    } else if (type == "spreadsheet") {
        auto xls = tools3000::core::OfficeAndPdfPreview::extractXlsxPreview(filePath);
        if (xls.ok) {
            json sheetsJson = json::array();
            bool anySheetTruncated = xls.truncatedSheets;
            for (const auto& sh : xls.sheets) {
                if (sh.truncatedRows || sh.truncatedCols) {
                    anySheetTruncated = true;
                }
                json mergesJson = json::array();
                for (const auto& mg : sh.merges) {
                    mergesJson.push_back({mg.startRow, mg.startCol, mg.endRow, mg.endCol});
                }
                json shObj = {
                    {"name", sh.name},
                    {"rows", sh.rows},
                    {"truncatedRows", sh.truncatedRows},
                    {"truncatedCols", sh.truncatedCols}
                };
                if (!mergesJson.empty()) {
                    shObj["merges"] = std::move(mergesJson);
                }
                if (!sh.colWidths.empty()) {
                    shObj["colWidths"] = sh.colWidths;
                }
                sheetsJson.push_back(std::move(shObj));
            }
            payload["sheets"] = std::move(sheetsJson);
            payload["totalSheetCount"] = xls.totalSheetCount;
            payload["truncated"] = anySheetTruncated;
        } else if (!xls.encryptedOrUnsupported) {
            auto legacy = tools3000::core::OfficeAndPdfPreview::extractLegacyOfficePreview(filePath);
            if (legacy.ok) {
                payload["type"] = "document";
                payload["content"] = std::move(legacy.markdownText);
                payload["truncated"] = legacy.truncated;
            } else {
                auto decoded = tools3000::core::TextFilePreviewDecoder::readAndDecodeFile(filePath, sizeBytes);
                if (decoded.fileOpened && decoded.isReadableText && !decoded.utf8Text.empty()) {
                    const bool hasTab = decoded.utf8Text.find('\t') != std::string::npos;
                    payload["type"] = hasTab ? "csv" : "code";
                    if (hasTab) payload["csvDelimiter"] = "\t";
                    payload["encoding"] = decoded.encoding;
                    payload["truncated"] = decoded.truncated;
                    payload["content"] = std::move(decoded.utf8Text);
                } else {
                    payload["officeFallback"] = true;
                }
            }
        } else {
            payload["encrypted"] = true;
            payload["officeFallback"] = true;
        }
    } else if (type == "document") {
        auto doc = tools3000::core::OfficeAndPdfPreview::extractDocxOrPptxPreview(filePath, ext);
        if (doc.ok) {
            payload["content"] = std::move(doc.markdownText);
            payload["truncated"] = doc.truncated;
            payload["emptyDocument"] = doc.emptyDocument;
            payload["hasInlineImageMarkers"] = doc.hasInlineImageMarkers;
            if (!doc.embeddedImages.empty()) {
                payload["embeddedImages"] = std::move(doc.embeddedImages);
            }
        } else if (!doc.encryptedOrUnsupported) {
            auto legacy = tools3000::core::OfficeAndPdfPreview::extractLegacyOfficePreview(filePath);
            if (legacy.ok) {
                payload["content"] = std::move(legacy.markdownText);
                payload["truncated"] = legacy.truncated;
            } else {
                auto decoded = tools3000::core::TextFilePreviewDecoder::readAndDecodeFile(filePath, sizeBytes);
                if (decoded.fileOpened && decoded.isReadableText && !decoded.utf8Text.empty()) {
                    payload["type"] = "code";
                    payload["encoding"] = decoded.encoding;
                    payload["truncated"] = decoded.truncated;
                    payload["content"] = std::move(decoded.utf8Text);
                } else {
                    payload["officeFallback"] = true;
                }
            }
        } else {
            payload["encrypted"] = true;
            payload["officeFallback"] = true;
        }
    } else if (type == "presentation") {
        auto ppt = tools3000::core::OfficeAndPdfPreview::extractPptxPresentationPreview(filePath, 40);
        if (ppt.ok) {
            json slidesJson = json::array();
            for (const auto& sl : ppt.slides) {
                json tablesJson = json::array();
                for (const auto& tb : sl.tables) {
                    tablesJson.push_back(tb.rows);
                }
                slidesJson.push_back({
                    {"slideNumber", sl.slideNumber},
                    {"title", sl.title},
                    {"bodyBlocks", sl.bodyBlocks},
                    {"tables", std::move(tablesJson)},
                    {"images", sl.images},
                    {"notes", sl.notes}
                });
            }
            payload["presentation"] = {
                {"slideAspectRatio", ppt.slideAspectRatio},
                {"totalSlideCount", ppt.totalSlideCount},
                {"emptyPresentation", ppt.emptyPresentation},
                {"slides", std::move(slidesJson)}
            };
            payload["truncated"] = ppt.truncated;
        } else if (!ppt.encryptedOrUnsupported) {
            auto doc = tools3000::core::OfficeAndPdfPreview::extractDocxOrPptxPreview(filePath, "pptx");
            if (doc.ok) {
                payload["type"] = "document";
                payload["content"] = std::move(doc.markdownText);
                payload["truncated"] = doc.truncated;
                if (!doc.embeddedImages.empty()) {
                    payload["embeddedImages"] = std::move(doc.embeddedImages);
                }
            } else {
                payload["officeFallback"] = true;
            }
        } else {
            payload["encrypted"] = true;
            payload["officeFallback"] = true;
        }
    } else if (type == "office_legacy") {
        bool resolvedLegacy = false;
        // 新版 WPS (.wps/.et/.dps) 常见 OOXML 容器，优先走零依赖高速自研渲染
        if (ext == "et") {
            auto xls = tools3000::core::OfficeAndPdfPreview::extractXlsxPreview(filePath);
            if (xls.ok) {
                payload["type"] = "spreadsheet";
                json sheetsJson = json::array();
                for (const auto& sh : xls.sheets) {
                    json mergesJson = json::array();
                    for (const auto& mg : sh.merges) {
                        mergesJson.push_back({mg.startRow, mg.startCol, mg.endRow, mg.endCol});
                    }
                    json shObj = {
                        {"name", sh.name},
                        {"rows", sh.rows},
                        {"truncatedRows", sh.truncatedRows},
                        {"truncatedCols", sh.truncatedCols}
                    };
                    if (!mergesJson.empty()) shObj["merges"] = std::move(mergesJson);
                    if (!sh.colWidths.empty()) shObj["colWidths"] = sh.colWidths;
                    sheetsJson.push_back(std::move(shObj));
                }
                payload["sheets"] = std::move(sheetsJson);
                payload["totalSheetCount"] = xls.totalSheetCount;
                payload["truncated"] = xls.truncatedSheets;
                resolvedLegacy = true;
            }
        } else if (ext == "dps") {
            auto ppt = tools3000::core::OfficeAndPdfPreview::extractPptxPresentationPreview(filePath, 40);
            if (!ppt.ok && !ppt.encryptedOrUnsupported) {
                ppt = tools3000::core::OfficeAndPdfPreview::extractLegacyPptPresentationPreview(filePath, 40);
            }
            if (ppt.ok) {
                payload["type"] = "presentation";
                json slidesJson = json::array();
                for (const auto& sl : ppt.slides) {
                    json tablesJson = json::array();
                    for (const auto& tb : sl.tables) tablesJson.push_back(tb.rows);
                    slidesJson.push_back({
                        {"slideNumber", sl.slideNumber},
                        {"title", sl.title},
                        {"bodyBlocks", sl.bodyBlocks},
                        {"tables", std::move(tablesJson)},
                        {"images", sl.images},
                        {"notes", sl.notes}
                    });
                }
                payload["presentation"] = {
                    {"slideAspectRatio", ppt.slideAspectRatio},
                    {"totalSlideCount", ppt.totalSlideCount},
                    {"emptyPresentation", ppt.emptyPresentation},
                    {"slides", std::move(slidesJson)}
                };
                payload["truncated"] = ppt.truncated;
                resolvedLegacy = true;
            } else if (ppt.encryptedOrUnsupported) {
                payload["encrypted"] = true;
                payload["officeFallback"] = true;
                resolvedLegacy = true;
            }
        } else if (ext == "ppt") {
            auto ppt = tools3000::core::OfficeAndPdfPreview::extractLegacyPptPresentationPreview(filePath, 40);
            if (ppt.ok) {
                payload["type"] = "presentation";
                json slidesJson = json::array();
                for (const auto& sl : ppt.slides) {
                    json tablesJson = json::array();
                    for (const auto& tb : sl.tables) tablesJson.push_back(tb.rows);
                    slidesJson.push_back({
                        {"slideNumber", sl.slideNumber},
                        {"title", sl.title},
                        {"bodyBlocks", sl.bodyBlocks},
                        {"tables", std::move(tablesJson)},
                        {"images", sl.images},
                        {"notes", sl.notes}
                    });
                }
                payload["presentation"] = {
                    {"slideAspectRatio", ppt.slideAspectRatio},
                    {"totalSlideCount", ppt.totalSlideCount},
                    {"emptyPresentation", ppt.emptyPresentation},
                    {"slides", std::move(slidesJson)}
                };
                payload["truncated"] = ppt.truncated;
                resolvedLegacy = true;
            } else if (ppt.encryptedOrUnsupported) {
                payload["encrypted"] = true;
                payload["officeFallback"] = true;
                resolvedLegacy = true;
            }
        } else if (ext == "wps") {
            auto doc = tools3000::core::OfficeAndPdfPreview::extractDocxOrPptxPreview(filePath, "docx");
            if (doc.ok) {
                payload["type"] = "document";
                payload["content"] = std::move(doc.markdownText);
                payload["truncated"] = doc.truncated;
                payload["emptyDocument"] = doc.emptyDocument;
                payload["hasInlineImageMarkers"] = doc.hasInlineImageMarkers;
                if (!doc.embeddedImages.empty()) payload["embeddedImages"] = std::move(doc.embeddedImages);
                resolvedLegacy = true;
            }
        }

        if (!resolvedLegacy) {
            auto legacy = tools3000::core::OfficeAndPdfPreview::extractLegacyOfficePreview(filePath);
            if (legacy.ok) {
                payload["type"] = "document";
                payload["content"] = std::move(legacy.markdownText);
                payload["truncated"] = legacy.truncated;
            } else {
                payload["officeFallback"] = true;
            }
        }
    } else if (type == "pdf") {
        auto pdf = tools3000::core::OfficeAndPdfPreview::renderPdfPreviewPages(filePath, 6, 1240);
        if (pdf.passwordProtected) {
            payload["pdfPasswordProtected"] = true;
        } else if (pdf.ok) {
            payload["pdfPageCount"] = pdf.totalPageCount;
            payload["pdfPages"] = std::move(pdf.pageDataUris);
        }
    } else if (type == "vector_design") {
        auto pdf = tools3000::core::OfficeAndPdfPreview::renderAiOrEpsPreviewPages(filePath, 6, 1240);
        if (pdf.passwordProtected) {
            payload["type"] = "pdf";
            payload["pdfPasswordProtected"] = true;
        } else if (pdf.ok) {
            payload["type"] = "pdf";
            payload["pdfPageCount"] = pdf.totalPageCount;
            payload["pdfPages"] = std::move(pdf.pageDataUris);
        } else {
            auto snap = tools3000::core::DesignAndCadPreview::extractCadOr3dSnapshotPreview(filePath, ext, true);
            if (!snap.metaSummary.empty()) {
                payload["designMeta"] = snap.metaSummary;
            }
            if (snap.ok) {
                payload["type"] = "image";
                payload["dataUri"] = std::move(snap.dataUri);
            } else {
                payload["designFallback"] = true;
            }
        }
    } else if (type == "psd") {
        auto psd = tools3000::core::DesignAndCadPreview::extractPsdPreview(filePath, 2560, true);
        if (!psd.metaSummary.empty()) {
            payload["designMeta"] = psd.metaSummary;
        }
        if (psd.ok) {
            payload["type"] = "image";
            payload["dataUri"] = std::move(psd.dataUri);
        } else {
            payload["designFallback"] = true;
        }
    } else if (type == "cdr") {
        auto cdr = tools3000::core::DesignAndCadPreview::extractCdrPreview(filePath, true);
        if (!cdr.metaSummary.empty()) {
            payload["designMeta"] = cdr.metaSummary;
        }
        if (cdr.ok) {
            payload["type"] = "image";
            payload["dataUri"] = std::move(cdr.dataUri);
            if (cdr.pageDataUris.size() > 1) {
                payload["imagePages"] = std::move(cdr.pageDataUris);
            }
        } else {
            payload["designFallback"] = true;
        }
    } else if (type == "cad_snapshot") {
        auto snap = tools3000::core::DesignAndCadPreview::extractCadOr3dSnapshotPreview(filePath, ext, true);
        if (!snap.metaSummary.empty()) {
            payload["designMeta"] = snap.metaSummary;
        }
        if (snap.ok) {
            payload["type"] = "image";
            payload["dataUri"] = std::move(snap.dataUri);
            payload["previewNoteKind"] = "cad_snapshot";
        } else {
            payload["designFallback"] = true;
        }
    } else if (type == "cad_dxf") {
        auto dxf = tools3000::core::DesignAndCadPreview::extractDxfVectorPreview(filePath, 30000);
        if (dxf.ok) {
            payload["encoding"] = dxf.encoding;
            payload["truncated"] = dxf.truncated;

            json layersJson = json::array();
            for (const auto& ly : dxf.layers) {
                layersJson.push_back({
                    {"name", ly.name},
                    {"colorHex", ly.colorHex},
                    {"adaptive", ly.adaptiveDefaultColor},
                    {"count", ly.entityCount}
                });
            }

            json entsJson = json::array();
            for (const auto& ent : dxf.entities) {
                json coordsJson = json::array();
                for (double c : ent.coords) {
                    coordsJson.push_back(roundCoordForJson(c));
                }
                json item = {
                    {"k", static_cast<int>(ent.kind)},
                    {"l", ent.layer},
                    {"c", ent.colorHex},
                    {"a", ent.adaptiveDefaultColor},
                    {"pts", std::move(coordsJson)}
                };
                if (ent.closed) item["cl"] = true;
                if (ent.kind == tools3000::core::DxfEntityKind::Circle ||
                    ent.kind == tools3000::core::DxfEntityKind::Arc) {
                    item["r"] = roundCoordForJson(ent.radius);
                }
                if (ent.kind == tools3000::core::DxfEntityKind::Arc) {
                    item["sa"] = roundCoordForJson(ent.startAngleDeg);
                    item["ea"] = roundCoordForJson(ent.endAngleDeg);
                }
                if (ent.kind == tools3000::core::DxfEntityKind::Text) {
                    item["th"] = roundCoordForJson(ent.textHeight);
                    if (std::abs(ent.rotationDeg) > 1e-3) {
                        item["rot"] = roundCoordForJson(ent.rotationDeg);
                    }
                    item["t"] = ent.text;
                }
                entsJson.push_back(std::move(item));
            }

            payload["dxfData"] = {
                {"totalEntities", dxf.totalEntities},
                {"bounds", {
                    roundCoordForJson(dxf.bounds[0]),
                    roundCoordForJson(dxf.bounds[1]),
                    roundCoordForJson(dxf.bounds[2]),
                    roundCoordForJson(dxf.bounds[3])
                }},
                {"layers", std::move(layersJson)},
                {"entities", std::move(entsJson)}
            };
        } else {
            payload["designFallback"] = true;
        }
    } else if (type == "model_3d") {
        auto mesh = tools3000::core::DesignAndCadPreview::extract3dMeshPreview(filePath, ext, 50000);
        if (mesh.ok) {
            payload["truncated"] = mesh.truncated;
            payload["designMeta"] = mesh.formatLabel;
            payload["meshData"] = {
                {"formatLabel", mesh.formatLabel},
                {"totalTriangles", mesh.totalTriangles},
                {"sampledTriangles", mesh.sampledTriangles},
                {"dimensions", {
                    roundCoordForJson(mesh.dimensions[0]),
                    roundCoordForJson(mesh.dimensions[1]),
                    roundCoordForJson(mesh.dimensions[2])
                }},
                {"positionsBase64", encodeFloat32BufferBase64(mesh.positions)}
            };
        } else {
            payload["designFallback"] = true;
        }
    } else if (type == "image" && isExtendedWicImageExt(ext)) {
        auto snap = tools3000::core::DesignAndCadPreview::extractCadOr3dSnapshotPreview(filePath, ext, true);
        if (!snap.metaSummary.empty()) {
            payload["designMeta"] = snap.metaSummary;
        }
        if (snap.ok) {
            payload["dataUri"] = std::move(snap.dataUri);
        } else {
            payload["imageFallbackFailed"] = true;
        }
    } else if (type == "video" && isVideoNeedsProbeFallbackImmediately(ext)) {
        payload["videoNeedsProbe"] = true;
    } else if (type == "archive") {
        auto arch = tools3000::core::ArchivePreview::inspectArchive(filePath, 2000);
        json entriesJson = json::array();
        for (const auto& item : arch.entries) {
            entriesJson.push_back({
                {"path", item.path},
                {"isDirectory", item.isDirectory},
                {"size", item.uncompressedSize},
                {"formattedSize", item.isDirectory ? "-" : formatFileSize(item.uncompressedSize)},
                {"compressedSize", item.compressedSize},
                {"encrypted", item.encrypted},
                {"modified", item.modified}
            });
        }
        payload["archiveData"] = {
            {"ok", arch.ok},
            {"format", arch.format},
            {"detailNote", arch.detailNote},
            {"encrypted", arch.encrypted},
            {"truncated", arch.truncated},
            {"totalEntries", arch.totalEntries},
            {"totalFiles", arch.totalFiles},
            {"totalFolders", arch.totalFolders},
            {"totalUncompressedBytes", arch.totalUncompressedBytes},
            {"formattedUncompressedSize", formatFileSize(arch.totalUncompressedBytes)},
            {"entries", std::move(entriesJson)}
        };
    } else if (type == "font") {
        auto font = tools3000::core::FontPreview::inspectFont(filePath);
        json axesJson = json::array();
        for (const auto& ax : font.axes) {
            axesJson.push_back({
                {"tag", ax.tag},
                {"min", ax.minValue},
                {"default", ax.defaultValue},
                {"max", ax.maxValue}
            });
        }
        payload["fontData"] = {
            {"ok", font.ok},
            {"format", font.format},
            {"familyName", font.familyName},
            {"subfamilyName", font.subfamilyName},
            {"fullName", font.fullName},
            {"version", font.version},
            {"copyright", font.copyright},
            {"designer", font.designer},
            {"glyphCount", font.glyphCount},
            {"weightClass", font.weightClass},
            {"isItalic", font.isItalic},
            {"isVariable", font.isVariable},
            {"hasCjkSupport", font.hasCjkSupport},
            {"faceCount", font.faceCount},
            {"faceNames", font.faceNames},
            {"axes", std::move(axesJson)}
        };
    } else if (type == "markdown" || type == "code" || type == "binary") {
        auto decoded = tools3000::core::TextFilePreviewDecoder::readAndDecodeFile(filePath, sizeBytes);
        if (decoded.fileOpened) {
            if (decoded.isReadableText) {
                if (type == "binary") {
                    payload["type"] = "code";
                }
                payload["encoding"] = decoded.encoding;
                payload["truncated"] = decoded.truncated;
                payload["content"] = std::move(decoded.utf8Text);
            } else {
                payload["type"] = "binary";
                payload["hexDump"] = std::move(decoded.hexDump);
            }
        }
    }

    // Office / CAD 系列格式探测本机是否注册了 Shell IPreviewHandler（供隔离 STA 子进程按需启动原生视图）
    if (!isDir && isNativeShellPreviewExtension(ext) && !payload.value("encrypted", false)) {
        const std::wstring clsid = queryShellPreviewHandlerClsid(L"." + tools3000::core::WinUtils::utf8ToWstring(ext));
        if (!clsid.empty()) {
            payload["nativePreviewAvailable"] = true;
            payload["_nativePreviewClsid"] = tools3000::core::WinUtils::wstringToUtf8(clsid);
        }
    }

    // 探测本机可用的高保真 Office->PDF 静默导出引擎（LibreOffice / PowerPoint / WPS）
    if (!isDir && isOfficePdfConvertibleExtension(ext) && !payload.value("encrypted", false)) {
        const std::string pdfEngine = detectAvailableOfficePdfEngineName();
        if (!pdfEngine.empty()) {
            payload["officePdfEngine"] = pdfEngine;
        }
    }

    // 标记主流视频格式是否支持 Windows 原生 MFPlay 硬解内嵌播放
    if (!isDir && type == "video") {
        payload["nativeVideoPlayable"] = isNativeVideoPlayableExtension(ext);
    }

    return payload;
}

// ─────────────────────────────────────────────────────────────────────────────
// GPUI 0.3.0 原生 QuickLook 增强解析辅助（PE/LNK/WIC/MediaMeta/4KB Hex/2000 项文件夹）
// ─────────────────────────────────────────────────────────────────────────────

std::string queryPeMachineArch(const std::wstring& filePath) {
    HANDLE hFile = CreateFileW(
        filePath.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (hFile == INVALID_HANDLE_VALUE) return {};
    uint8_t buf[1024]{};
    DWORD n = 0;
    const BOOL ok = ReadFile(hFile, buf, sizeof(buf), &n, nullptr);
    CloseHandle(hFile);
    if (!ok || n < 64 || buf[0] != 'M' || buf[1] != 'Z') return {};
    uint32_t peOff = 0;
    std::memcpy(&peOff, buf + 60, sizeof(peOff));
    if (peOff + 6 > n || std::memcmp(buf + peOff, "PE\0\0", 4) != 0) return {};
    uint16_t machine = 0;
    std::memcpy(&machine, buf + peOff + 4, sizeof(machine));
    switch (machine) {
        case 0x8664: return "x64 (AMD64)";
        case 0xAA64: return "ARM64";
        case 0x014C: return "x86 (32-bit)";
        case 0x01C4: return "ARM";
        default: return "PE";
    }
}

json extractPeVersionInfo(const std::wstring& filePath) {
    json out = json::object();
    const std::string arch = queryPeMachineArch(filePath);
    if (!arch.empty()) out["arch"] = arch;

    DWORD handle = 0;
    const DWORD verSize = GetFileVersionInfoSizeW(filePath.c_str(), &handle);
    if (verSize == 0 || verSize > 2u * 1024u * 1024u) {
        return out;
    }
    std::vector<uint8_t> verData(verSize);
    if (!GetFileVersionInfoW(filePath.c_str(), handle, verSize, verData.data())) {
        return out;
    }
    struct LangCp { WORD lang; WORD cp; };
    LangCp* trans = nullptr;
    UINT transBytes = 0;
    WORD lang = 0x0409;
    WORD cp = 0x04B0;
    if (VerQueryValueW(verData.data(), L"\\VarFileInfo\\Translation",
                       reinterpret_cast<LPVOID*>(&trans), &transBytes) &&
        trans && transBytes >= sizeof(LangCp)) {
        lang = trans[0].lang;
        cp = trans[0].cp;
    }
    auto queryField = [&](const wchar_t* fieldName) -> std::string {
        wchar_t subBlock[128]{};
        std::swprintf(subBlock, std::size(subBlock), L"\\StringFileInfo\\%04x%04x\\%ls", lang, cp, fieldName);
        LPWSTR val = nullptr;
        UINT len = 0;
        if (VerQueryValueW(verData.data(), subBlock, reinterpret_cast<LPVOID*>(&val), &len) &&
            val && len > 0) {
            return tools3000::core::WinUtils::wstringToUtf8(std::wstring(val));
        }
        return {};
    };
    const std::string product = queryField(L"ProductName");
    const std::string company = queryField(L"CompanyName");
    const std::string version = queryField(L"FileVersion");
    const std::string desc = queryField(L"FileDescription");
    const std::string origName = queryField(L"OriginalFilename");
    if (!product.empty()) out["productName"] = product;
    if (!company.empty()) out["companyName"] = company;
    if (!version.empty()) out["fileVersion"] = version;
    if (!desc.empty()) out["fileDescription"] = desc;
    if (!origName.empty()) out["originalFilename"] = origName;
    return out;
}

json extractShellLinkInfo(const std::wstring& filePath) {
    json out = json::object();
    const HRESULT hrCo = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    const bool needUninit = SUCCEEDED(hrCo);
    {
        ComPtr<IShellLinkW> link;
        if (SUCCEEDED(CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&link)))) {
            ComPtr<IPersistFile> pf;
            if (SUCCEEDED(link.As(&pf)) && SUCCEEDED(pf->Load(filePath.c_str(), STGM_READ))) {
                wchar_t target[MAX_PATH * 2]{};
                wchar_t args[1024]{};
                wchar_t workDir[MAX_PATH * 2]{};
                wchar_t desc[1024]{};
                WIN32_FIND_DATAW wfd{};
                if (SUCCEEDED(link->GetPath(target, static_cast<int>(std::size(target)), &wfd, SLGP_RAWPATH)) &&
                    target[0] != L'\0') {
                    out["targetPath"] = tools3000::core::WinUtils::wstringToUtf8(target);
                }
                if (SUCCEEDED(link->GetArguments(args, static_cast<int>(std::size(args)))) && args[0] != L'\0') {
                    out["arguments"] = tools3000::core::WinUtils::wstringToUtf8(args);
                }
                if (SUCCEEDED(link->GetWorkingDirectory(workDir, static_cast<int>(std::size(workDir)))) &&
                    workDir[0] != L'\0') {
                    out["workingDir"] = tools3000::core::WinUtils::wstringToUtf8(workDir);
                }
                if (SUCCEEDED(link->GetDescription(desc, static_cast<int>(std::size(desc)))) && desc[0] != L'\0') {
                    out["description"] = tools3000::core::WinUtils::wstringToUtf8(desc);
                }
            }
        }
    }
    if (needUninit) CoUninitialize();
    return out;
}

bool probeWicImageDimensions(const std::wstring& filePath, uint32_t& outW, uint32_t& outH) {
    outW = 0;
    outH = 0;
    const HRESULT hrCo = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    const bool needUninit = SUCCEEDED(hrCo);
    bool ok = false;
    {
        ComPtr<IWICImagingFactory> factory;
        if (SUCCEEDED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&factory)))) {
            ComPtr<IWICBitmapDecoder> decoder;
            if (SUCCEEDED(factory->CreateDecoderFromFilename(
                    filePath.c_str(), nullptr, GENERIC_READ, WICDecodeMetadataCacheOnDemand, &decoder))) {
                ComPtr<IWICBitmapFrameDecode> frame;
                if (SUCCEEDED(decoder->GetFrame(0, &frame))) {
                    UINT w = 0, h = 0;
                    if (SUCCEEDED(frame->GetSize(&w, &h)) && w > 0 && h > 0) {
                        outW = static_cast<uint32_t>(w);
                        outH = static_cast<uint32_t>(h);
                        ok = true;
                    }
                }
            }
        }
    }
    if (needUninit) CoUninitialize();
    return ok;
}

json extractShellMediaMeta(const std::wstring& filePath) {
    json out = json::object();
    if (filePath.empty()) return out;

    uint64_t fileSize = 0;
    uint64_t fileMtime = 0;
    WIN32_FILE_ATTRIBUTE_DATA statData{};
    if (GetFileAttributesExW(filePath.c_str(), GetFileExInfoStandard, &statData)) {
        fileSize = (static_cast<uint64_t>(statData.nFileSizeHigh) << 32) | statData.nFileSizeLow;
        fileMtime = (static_cast<uint64_t>(statData.ftLastWriteTime.dwHighDateTime) << 32) |
                    statData.ftLastWriteTime.dwLowDateTime;
    }

    struct CachedMediaMeta {
        uint64_t size = 0;
        uint64_t mtime = 0;
        json meta;
    };
    static std::mutex s_mediaMetaCacheMutex;
    static std::unordered_map<std::wstring, CachedMediaMeta> s_mediaMetaCache;
    const std::wstring cacheKey = tools3000::core::WinUtils::toLower(filePath);
    {
        std::lock_guard<std::mutex> lock(s_mediaMetaCacheMutex);
        auto it = s_mediaMetaCache.find(cacheKey);
        if (it != s_mediaMetaCache.end() &&
            it->second.size == fileSize &&
            it->second.mtime == fileMtime) {
            return it->second.meta;
        }
    }

    // 通过短命隔离 Shell Worker 批量提取音视频系统属性，杜绝主进程直接调用 SHGetPropertyStoreFromParsingName 污染
    tools3000::core::ShellPropertyBatchItem item{};
    item.filePath = filePath;
    item.isDirectory = false;
    item.allowDefaultFallback = true;
    item.properties = {
        "duration",
        "audioBitRate",
        "System.Video.FrameWidth",
        "System.Video.FrameHeight",
        "title",
        "artist",
        "album",
    };

    std::unordered_map<std::wstring, std::unordered_map<std::string, tools3000::core::ShellPropertyValue>> batchResult;
    if (tools3000::core::OutOfProcessShellWorker::extractPropertiesBatchOutOfProcess({std::move(item)}, batchResult, 3500u)) {
        if (auto it = batchResult.find(filePath); it != batchResult.end()) {
            const auto& props = it->second;
            if (auto pit = props.find("duration"); pit != props.end() && pit->second.sortNumber && *pit->second.sortNumber > 0.0) {
                out["durationSec"] = *pit->second.sortNumber;
            }
            if (auto pit = props.find("audioBitRate"); pit != props.end() && pit->second.sortNumber && *pit->second.sortNumber >= 1000.0) {
                out["bitrateKbps"] = static_cast<uint64_t>(*pit->second.sortNumber / 1000.0);
            }
            uint64_t vw = 0;
            uint64_t vh = 0;
            if (auto pit = props.find("System.Video.FrameWidth"); pit != props.end() && pit->second.sortNumber && *pit->second.sortNumber > 0.0) {
                vw = static_cast<uint64_t>(*pit->second.sortNumber);
            }
            if (auto pit = props.find("System.Video.FrameHeight"); pit != props.end() && pit->second.sortNumber && *pit->second.sortNumber > 0.0) {
                vh = static_cast<uint64_t>(*pit->second.sortNumber);
            }
            if (vw > 0 && vh > 0) {
                out["width"] = vw;
                out["height"] = vh;
            }
            if (auto pit = props.find("title"); pit != props.end() && !pit->second.display.empty()) {
                out["title"] = pit->second.display;
            }
            if (auto pit = props.find("artist"); pit != props.end() && !pit->second.display.empty()) {
                out["artist"] = pit->second.display;
            }
            if (auto pit = props.find("album"); pit != props.end() && !pit->second.display.empty()) {
                out["album"] = pit->second.display;
            }
        }
    }

    {
        std::lock_guard<std::mutex> lock(s_mediaMetaCacheMutex);
        if (s_mediaMetaCache.size() >= 256u) {
            s_mediaMetaCache.clear();
        }
        s_mediaMetaCache[cacheKey] = CachedMediaMeta{fileSize, fileMtime, out};
    }
    return out;
}

std::string readExtendedHexDump(const std::wstring& filePath, size_t maxBytes = 4096) {
    HANDLE hFile = CreateFileW(
        filePath.c_str(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr, OPEN_EXISTING, FILE_FLAG_SEQUENTIAL_SCAN, nullptr);
    if (hFile == INVALID_HANDLE_VALUE) return {};
    std::vector<uint8_t> buf(maxBytes);
    DWORD n = 0;
    const BOOL ok = ReadFile(hFile, buf.data(), static_cast<DWORD>(buf.size()), &n, nullptr);
    CloseHandle(hFile);
    if (!ok || n == 0) return {};
    std::ostringstream ss;
    for (DWORD off = 0; off < n; off += 16) {
        char line[128]{};
        int pos = std::snprintf(line, sizeof(line), "%08X  ", static_cast<unsigned int>(off));
        for (DWORD i = 0; i < 16; ++i) {
            if (i == 8 && pos < static_cast<int>(sizeof(line)) - 2) line[pos++] = ' ';
            if (off + i < n) {
                pos += std::snprintf(line + pos, sizeof(line) - pos, "%02X ", buf[off + i]);
            } else {
                pos += std::snprintf(line + pos, sizeof(line) - pos, "   ");
            }
        }
        pos += std::snprintf(line + pos, sizeof(line) - pos, " |");
        for (DWORD i = 0; i < 16 && off + i < n; ++i) {
            const uint8_t b = buf[off + i];
            line[pos++] = (b >= 0x20 && b <= 0x7E) ? static_cast<char>(b) : '.';
        }
        line[pos++] = '|';
        line[pos++] = '\n';
        line[pos] = '\0';
        ss << line;
    }
    return ss.str();
}

} // namespace

void QuickLookWindow::syncGpuiWindowState(
    bool visible, bool pinned, uintptr_t hwnd, const std::wstring& path, bool mediaPlaying) {
    m_gpuiVisible.store(visible, std::memory_order_release);
    m_gpuiPinned.store(pinned, std::memory_order_release);
    m_gpuiHwnd.store(hwnd, std::memory_order_release);
    m_gpuiMediaPlaying.store(mediaPlaying, std::memory_order_release);
    {
        std::lock_guard lock(m_gpuiPathMutex);
        if (visible && !path.empty()) {
            m_gpuiCurrentFilePath = normalizePreviewFilePath(path);
        } else if (!visible) {
            m_gpuiCurrentFilePath.clear();
        }
    }
    if (!visible) {
        stopNativePreviewHost();
        stopVideoPlayback();
    }
}

void QuickLookWindow::syncGpuiSearchState(bool visible, uintptr_t hwnd) {
    m_gpuiSearchVisible.store(visible, std::memory_order_release);
    // 仅在收到有效非零 HWND 时更新缓存，避免隐藏时清零导致快速连续 Alt+Space 误判非自身窗口
    if (hwnd != 0) {
        m_gpuiSearchHwnd.store(hwnd, std::memory_order_release);
    }
}

bool QuickLookWindow::isGpuiSearchVisible() const noexcept {
    if (!m_gpuiSearchVisible.load(std::memory_order_acquire)) return false;
    const HWND h = reinterpret_cast<HWND>(m_gpuiSearchHwnd.load(std::memory_order_acquire));
    return h && IsWindow(h) && IsWindowVisible(h);
}

bool QuickLookWindow::isGpuiSearchForeground() const noexcept {
    if (!isGpuiSearchVisible()) return false;
    const HWND h = reinterpret_cast<HWND>(m_gpuiSearchHwnd.load(std::memory_order_acquire));
    const HWND fg = GetForegroundWindow();
    return fg != nullptr && h != nullptr && (fg == h || IsChild(h, fg));
}

HWND QuickLookWindow::gpuiSearchHwnd() const noexcept {
    return reinterpret_cast<HWND>(m_gpuiSearchHwnd.load(std::memory_order_acquire));
}

std::wstring QuickLookWindow::currentFilePath() const {
    std::lock_guard lock(m_gpuiPathMutex);
    return m_gpuiCurrentFilePath;
}

HWND QuickLookWindow::getHwnd() const {
    const HWND h = reinterpret_cast<HWND>(m_gpuiHwnd.load(std::memory_order_acquire));
    return (h && IsWindow(h)) ? h : nullptr;
}

bool QuickLookWindow::isPinned() const noexcept {
    return m_gpuiPinned.load(std::memory_order_acquire);
}

std::string QuickLookWindow::buildInspectPayloadJson(const std::wstring& filePath, size_t maxTextBytes) {
    const std::wstring normalized = normalizePreviewFilePath(filePath);
    json payload = generateFilePreviewPayload(normalized);
    if (!payload.value("exists", false) ||
        payload.value("cloudPlaceholder", false) ||
        payload.value("networkUnavailable", false)) {
        if (payload.contains("_nativePreviewClsid")) {
            payload.erase("_nativePreviewClsid");
        }
        return payload.dump(-1, ' ', false, json::error_handler_t::replace);
    }

    const std::wstring effectivePath = [&]() -> std::wstring {
        const std::wstring fromPayload = tools3000::core::WinUtils::utf8ToWstring(payload.value("path", ""));
        return fromPayload.empty() ? normalized : fromPayload;
    }();
    const bool isDir = payload.value("isDirectory", false);
    const std::string ext = payload.value("extension", "");
    const std::string type = payload.value("type", "");
    const uintmax_t sizeBytes = payload.value("size", static_cast<uintmax_t>(0));

    // 1. 文件夹升级：从 50 项扩充至 2000 项 + 完整修改时间/扩展名/子目录与文件计数，支持钻取与排序
    if (isDir) {
        std::error_code ec;
        std::filesystem::path p(effectivePath);
        json children = json::array();
        size_t totalDirs = 0;
        size_t totalFiles = 0;
        uintmax_t directBytes = 0;
        bool truncatedDir = false;
        constexpr size_t kGpuiFolderLimit = 2000;
        for (const auto& entry : std::filesystem::directory_iterator(
                 p, std::filesystem::directory_options::skip_permission_denied, ec)) {
            const bool childIsDir = entry.is_directory(ec);
            if (childIsDir) ++totalDirs;
            else ++totalFiles;
            const uintmax_t childSize = childIsDir ? 0 : entry.file_size(ec);
            directBytes += childSize;
            if (children.size() < kGpuiFolderLimit) {
                const std::string childExt = extractLowerExtUtf8(entry.path(), childIsDir);
                children.push_back({
                    {"name", tools3000::core::WinUtils::wstringToUtf8(entry.path().filename().wstring())},
                    {"path", tools3000::core::WinUtils::wstringToUtf8(entry.path().wstring())},
                    {"isDirectory", childIsDir},
                    {"extension", childExt},
                    {"size", childSize},
                    {"formattedSize", childIsDir ? "-" : formatFileSize(childSize)},
                    {"modified", formatTimePoint(entry.last_write_time(ec))}
                });
            } else {
                truncatedDir = true;
            }
        }
        payload["folderChildren"] = std::move(children);
        payload["folderTotalDirs"] = totalDirs;
        payload["folderTotalFiles"] = totalFiles;
        payload["folderDirectBytes"] = directBytes;
        payload["folderDirectSizeLabel"] = formatFileSize(directBytes);
        payload["truncated"] = truncatedDir;
    }

    // 2. 大文本/代码/Markdown/CSV/HTML 支持按需放宽读取上限（最高 2MB）
    if (!isDir && maxTextBytes > kMaxTextPreviewBytes &&
        (type == "code" || type == "markdown" || type == "csv" || type == "html")) {
        auto decoded = tools3000::core::TextFilePreviewDecoder::readAndDecodeFile(
            effectivePath, sizeBytes, maxTextBytes);
        if (decoded.fileOpened && decoded.isReadableText) {
            payload["encoding"] = decoded.encoding;
            payload["truncated"] = decoded.truncated;
            payload["content"] = std::move(decoded.utf8Text);
        }
    }

    // 3. 图片原始宽高快速 WIC 探测（用于 GPUI 初始窗口自适应比例与底栏尺寸展示）
    if (!isDir && type == "image" && ext != "svg") {
        uint32_t iw = 0, ih = 0;
        if (probeWicImageDimensions(effectivePath, iw, ih)) {
            payload["imageWidth"] = iw;
            payload["imageHeight"] = ih;
        }
    }

    // 4. 音视频系统属性元信息（时长 / 码率 / 分辨率 / 艺术家 / 专辑 / 标题）
    if (!isDir && (type == "audio" || type == "video")) {
        json mm = extractShellMediaMeta(effectivePath);
        if (!mm.empty()) {
            payload["mediaMeta"] = std::move(mm);
        }
        // 视频同时附加高清首帧缩略图兜底（若未触发 FFmpeg 5 帧探针）
        if (type == "video" && !payload.contains("dataUri")) {
            auto snap = tools3000::core::DesignAndCadPreview::extractCadOr3dSnapshotPreview(effectivePath, ext, true);
            if (snap.ok && !snap.dataUri.empty()) {
                payload["posterDataUri"] = std::move(snap.dataUri);
            }
        }
    }

    // 5. 二进制 / 可执行文件 / 快捷方式增强（PE 版本与架构 + LNK 目标 + 4KB 带偏移/ASCII 专业 Hex）
    if (!isDir && type == "binary") {
        if (ext == "exe" || ext == "dll" || ext == "sys" || ext == "ocx" || ext == "scr") {
            json pe = extractPeVersionInfo(effectivePath);
            if (!pe.empty()) payload["peInfo"] = std::move(pe);
        } else if (ext == "lnk") {
            json lnk = extractShellLinkInfo(effectivePath);
            if (!lnk.empty()) payload["lnkInfo"] = std::move(lnk);
        }
        const std::string extHex = readExtendedHexDump(effectivePath, 4096);
        if (!extHex.empty()) {
            payload["hexDumpFormatted"] = extHex;
        }
    }

    // 6. 移除内部私有字段
    if (payload.contains("_nativePreviewClsid")) {
        payload.erase("_nativePreviewClsid");
    }

    return payload.dump(-1, ' ', false, json::error_handler_t::replace);
}

std::string QuickLookWindow::probeVideoMediaJson(const std::wstring& filePath) {
    const auto probePath = tools3000::common::safe_path::probePathSafe(normalizePreviewFilePath(filePath));
    if (!probePath.isAccessibleFile()) {
        return R"({"ok":false})";
    }
    std::stop_source ss;
    json probe = runIsolatedMediaProbeWorker(probePath.resolvedPath, ss.get_token());
    if (!probe.is_object() || probe.empty()) {
        return R"({"ok":false})";
    }
    return probe.dump(-1, ' ', false, json::error_handler_t::replace);
}

std::wstring QuickLookWindow::resolveSiblingPathSync(const std::wstring& basePath, int delta) {
    if (delta == 0 || basePath.empty()) return {};
    const std::wstring normBase = normalizePreviewFilePath(basePath);
    HWND sourceExplorer = nullptr;
    std::vector<std::wstring> cachedOrdered;
    {
        std::lock_guard lock(m_explorerOrderMutex);
        sourceExplorer = m_sourceExplorerHwnd;
        if (sourceExplorer && IsWindow(sourceExplorer) &&
            sourceExplorer == m_cachedExplorerHwnd &&
            !m_cachedExplorerOrderedPaths.empty() &&
            (GetTickCount64() - m_cachedExplorerTick) <= 15000ULL) {
            cachedOrdered = m_cachedExplorerOrderedPaths;
        }
    }

    std::wstring nextPath;
    if (!cachedOrdered.empty()) {
        nextPath = resolveOrderedSiblingPath(cachedOrdered, normBase, delta);
    }
    if (nextPath.empty() && sourceExplorer && IsWindow(sourceExplorer)) {
        auto ordered = queryExplorerOrderedFiles(sourceExplorer, normBase);
        if (!ordered.empty()) {
            nextPath = resolveOrderedSiblingPath(ordered, normBase, delta);
            std::lock_guard lock(m_explorerOrderMutex);
            if (m_sourceExplorerHwnd == sourceExplorer) {
                m_cachedExplorerHwnd = sourceExplorer;
                m_cachedExplorerTick = GetTickCount64();
                m_cachedExplorerOrderedPaths = std::move(ordered);
            }
        }
    }
    if (nextPath.empty()) {
        nextPath = resolveSiblingPreviewPath(normBase, delta);
    }
    if (!nextPath.empty() && sourceExplorer && IsWindow(sourceExplorer)) {
        (void)syncExplorerSelectionToPath(sourceExplorer, nextPath);
    }
    return nextPath;
}

bool QuickLookWindow::copyImageToClipboard(const std::wstring& filePath, const std::string& dataUri) {
    std::wstring sourceFile = filePath;
    std::wstring tempFile;
    if (!dataUri.empty() && writeDataUriToTempImageFile(dataUri, tempFile)) {
        sourceFile = tempFile;
    } else if (!sourceFile.empty()) {
        const auto probe = tools3000::common::safe_path::probePathSafe(normalizePreviewFilePath(sourceFile));
        if (!probe.isAccessibleFile()) return false;
        sourceFile = probe.resolvedPath;
    }
    if (sourceFile.empty()) return false;

    const HRESULT hrCo = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    const bool needUninit = SUCCEEDED(hrCo);
    bool copied = false;
    {
        ComPtr<IWICImagingFactory> factory;
        if (SUCCEEDED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&factory)))) {
            ComPtr<IWICBitmapDecoder> decoder;
            if (SUCCEEDED(factory->CreateDecoderFromFilename(
                    sourceFile.c_str(), nullptr, GENERIC_READ, WICDecodeMetadataCacheOnLoad, &decoder))) {
                ComPtr<IWICBitmapFrameDecode> frame;
                if (SUCCEEDED(decoder->GetFrame(0, &frame))) {
                    ComPtr<IWICFormatConverter> conv;
                    if (SUCCEEDED(factory->CreateFormatConverter(&conv)) &&
                        SUCCEEDED(conv->Initialize(frame.Get(), GUID_WICPixelFormat32bppBGRA,
                                                   WICBitmapDitherTypeNone, nullptr, 0.0, WICBitmapPaletteTypeCustom))) {
                        UINT w = 0, h = 0;
                        if (SUCCEEDED(conv->GetSize(&w, &h)) && w > 0 && h > 0 &&
                            static_cast<uint64_t>(w) * h <= 64ULL * 1024ULL * 1024ULL) {
                            const size_t stride = static_cast<size_t>(w) * 4u;
                            const size_t imgBytes = stride * h;
                            std::vector<uint8_t> pixels(imgBytes);
                            if (SUCCEEDED(conv->CopyPixels(nullptr, static_cast<UINT>(stride),
                                                           static_cast<UINT>(imgBytes), pixels.data()))) {
                                const size_t dibBytes = sizeof(BITMAPINFOHEADER) + imgBytes;
                                HGLOBAL hMem = GlobalAlloc(GMEM_MOVEABLE, dibBytes);
                                if (hMem) {
                                    void* ptr = GlobalLock(hMem);
                                    if (ptr) {
                                        auto* bmi = reinterpret_cast<BITMAPINFOHEADER*>(ptr);
                                        std::memset(bmi, 0, sizeof(*bmi));
                                        bmi->biSize = sizeof(BITMAPINFOHEADER);
                                        bmi->biWidth = static_cast<LONG>(w);
                                        bmi->biHeight = -static_cast<LONG>(h); // top-down
                                        bmi->biPlanes = 1;
                                        bmi->biBitCount = 32;
                                        bmi->biCompression = BI_RGB;
                                        bmi->biSizeImage = static_cast<DWORD>(imgBytes);
                                        std::memcpy(reinterpret_cast<uint8_t*>(ptr) + sizeof(BITMAPINFOHEADER),
                                                    pixels.data(), imgBytes);
                                        GlobalUnlock(hMem);
                                        {
                                            tools3000::core::ScopedClipboardSession clipSession;
                                            if (clipSession.open(nullptr, 8, 8)) {
                                                EmptyClipboard();
                                                if (SetClipboardData(CF_DIB, hMem) != nullptr) {
                                                    copied = true;
                                                    hMem = nullptr;
                                                }
                                            }
                                        }
                                    }
                                    if (hMem) GlobalFree(hMem);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if (needUninit) CoUninitialize();
    if (!tempFile.empty()) {
        DeleteFileW(tempFile.c_str());
    }
    return copied;
}

bool QuickLookWindow::openWithDialog(const std::wstring& filePath) {
    if (filePath.empty()) return false;
    const std::wstring norm = normalizePreviewFilePath(filePath);
    wchar_t sysDir[MAX_PATH]{};
    if (GetSystemDirectoryW(sysDir, MAX_PATH) == 0) return false;
    const std::wstring rundll = std::wstring(sysDir) + L"\\rundll32.exe";
    const std::wstring args = L"shell32.dll,OpenAs_RunDLL " + norm;
    HINSTANCE res = ShellExecuteW(nullptr, L"open", rundll.c_str(), args.c_str(), nullptr, SW_SHOWNORMAL);
    return reinterpret_cast<uintptr_t>(res) > 32u;
}

std::string QuickLookWindow::extractArchiveToTempOrFolder(
    const std::wstring& archivePath, const std::string& entryPathUtf8) {
    const auto probe = tools3000::common::safe_path::probePathSafe(normalizePreviewFilePath(archivePath));
    if (probe.isCloudPlaceholder) {
        return R"({"ok":false,"error":"cloud_placeholder"})";
    }
    if (probe.isNetworkFailure()) {
        return R"({"ok":false,"error":"network_unavailable"})";
    }
    if (!probe.isAccessibleFile()) {
        return R"({"ok":false,"error":"archive_not_found"})";
    }
    const std::wstring normArchive = probe.resolvedPath;
    std::error_code ec;
    wchar_t sysDir[MAX_PATH]{};
    if (GetSystemDirectoryW(sysDir, MAX_PATH) == 0) {
        return R"({"ok":false,"error":"tar_unavailable"})";
    }
    const std::filesystem::path tarExe = std::filesystem::path(sysDir) / L"tar.exe";
    if (!std::filesystem::is_regular_file(tarExe, ec)) {
        return R"({"ok":false,"error":"tar_unavailable"})";
    }

    std::filesystem::path outDir;
    std::wstring cleanEntry;
    if (!entryPathUtf8.empty()) {
        // 安全校验：严格禁止路径穿越与绝对路径
        if (entryPathUtf8.find("..") != std::string::npos ||
            entryPathUtf8[0] == '/' || entryPathUtf8[0] == '\\' ||
            entryPathUtf8.find(':') != std::string::npos) {
            return R"({"ok":false,"error":"unsafe_entry_path"})";
        }
        cleanEntry = tools3000::core::WinUtils::utf8ToWstring(entryPathUtf8);
        outDir = std::filesystem::temp_directory_path(ec) / L"Tools3000_QLArchive" /
                 (L"ex_" + std::to_wstring(GetCurrentProcessId()) + L"_" + std::to_wstring(GetTickCount64()));
    } else {
        const std::filesystem::path ap(normArchive);
        outDir = ap.parent_path() / ap.stem();
        int idx = 1;
        while (std::filesystem::exists(outDir, ec) && idx < 100) {
            outDir = ap.parent_path() / (ap.stem().wstring() + L" (" + std::to_wstring(idx++) + L")");
        }
    }
    std::filesystem::create_directories(outDir, ec);

    std::wstring cmd = L"\"" + tarExe.wstring() + L"\" -xf \"" + normArchive + L"\" -C \"" + outDir.wstring() + L"\"";
    if (!cleanEntry.empty()) {
        cmd += L" -- \"" + cleanEntry + L"\"";
    }

    STARTUPINFOW si{};
    si.cb = sizeof(si);
    si.dwFlags = STARTF_USESHOWWINDOW;
    si.wShowWindow = SW_HIDE;
    PROCESS_INFORMATION pi{};
    if (!CreateProcessW(tarExe.wstring().c_str(), cmd.data(), nullptr, nullptr, FALSE,
                        CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS, nullptr,
                        outDir.wstring().c_str(), &si, &pi)) {
        return R"({"ok":false,"error":"tar_spawn_failed"})";
    }
    const DWORD waitRes = WaitForSingleObject(pi.hProcess, 15000);
    DWORD exitCode = 1;
    if (waitRes == WAIT_OBJECT_0) {
        GetExitCodeProcess(pi.hProcess, &exitCode);
    } else {
        TerminateProcess(pi.hProcess, 1);
    }
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);

    if (exitCode != 0) {
        return R"({"ok":false,"error":"extract_failed"})";
    }

    if (!cleanEntry.empty()) {
        const std::filesystem::path extractedFile = outDir / std::filesystem::path(cleanEntry);
        if (std::filesystem::is_regular_file(extractedFile, ec)) {
            json res = {
                {"ok", true},
                {"extractedFile", tools3000::core::WinUtils::wstringToUtf8(extractedFile.wstring())},
                {"outputDir", tools3000::core::WinUtils::wstringToUtf8(outDir.wstring())}
            };
            return res.dump();
        }
        return R"({"ok":false,"error":"entry_not_extracted"})";
    }

    json res = {
        {"ok", true},
        {"outputDir", tools3000::core::WinUtils::wstringToUtf8(outDir.wstring())}
    };
    return res.dump();
}

namespace {
constexpr wchar_t kQuickLookHostRelayClass[] = L"Tools3000_QLHostRelay";
constexpr UINT_PTR kQuickLookHostWatchdogTimerId = 0x5201;
constexpr UINT kQuickLookHostWatchdogIntervalMs = 250;
} // namespace

LRESULT CALLBACK QuickLookWindow::hostRelayWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto* self = reinterpret_cast<QuickLookWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (msg == WM_NCCREATE) {
        const auto* cs = reinterpret_cast<const CREATESTRUCTW*>(lParam);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(cs->lpCreateParams));
        return TRUE;
    }
    if (!self) {
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    switch (msg) {
        case WM_QUICKLOOK_PREVIEW_HOST_HWND:
            self->m_nativePreviewHost.handleWorkerHwndMessage(
                static_cast<uint32_t>(wParam),
                reinterpret_cast<HWND>(lParam));
            return 0;
        case WM_QUICKLOOK_PREVIEW_HOST_STATUS: {
            bool outReady = false;
            if (self->m_nativePreviewHost.handleWorkerStatusMessage(
                    static_cast<uint32_t>(wParam), lParam != 0, outReady)) {
                if (!outReady) {
                    self->m_nativeOfficeModeEnabled = false;
                }
                self->updateHostWatchdogTimer();
            }
            return 0;
        }
        case WM_QL_VIDEO_HOST_HWND:
            self->m_videoHost.handleWorkerHwndMessage(
                static_cast<uint32_t>(wParam),
                reinterpret_cast<HWND>(lParam));
            return 0;
        case WM_QL_VIDEO_HOST_STATUS: {
            bool changed = false;
            if (self->m_videoHost.handleWorkerStatusMessage(
                    static_cast<uint32_t>(wParam), static_cast<int>(lParam), changed)) {
                self->syncVideoStateMirror();
                self->updateHostWatchdogTimer();
            }
            return 0;
        }
        case WM_QL_VIDEO_HOST_DURATION:
            self->m_videoHost.handleWorkerDurationMessage(
                static_cast<uint32_t>(wParam), static_cast<uint64_t>(lParam));
            self->syncVideoStateMirror();
            return 0;
        case WM_QL_VIDEO_HOST_PROGRESS:
            self->m_videoHost.handleWorkerProgressMessage(wParam, static_cast<uint64_t>(lParam));
            self->syncVideoStateMirror();
            return 0;
        case WM_QL_VIDEO_HOST_DIMENSIONS:
            self->m_videoHost.handleWorkerDimensionsMessage(
                static_cast<uint32_t>(wParam),
                static_cast<uint32_t>(LOWORD(lParam)),
                static_cast<uint32_t>(HIWORD(lParam)));
            self->syncVideoStateMirror();
            return 0;
        case WM_QL_VIDEO_HOST_CLICK:
            (void)self->m_videoHost.handleWorkerClickMessage(static_cast<uint32_t>(wParam));
            self->syncVideoStateMirror();
            return 0;
        case WM_TIMER:
            if (wParam == kQuickLookHostWatchdogTimerId) {
                const uint64_t now = GetTickCount64();
                if (self->m_nativePreviewHost.pollHealthAndTimeout(now)) {
                    self->m_nativeOfficeModeEnabled = false;
                }
                if (self->m_videoHost.pollHealthAndTimeout(now)) {
                    self->syncVideoStateMirror();
                }
                self->updateHostWatchdogTimer();
                return 0;
            }
            break;
        default:
            break;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

HWND QuickLookWindow::ensureHostRelayWindow() {
    if (m_hostRelayHwnd && IsWindow(m_hostRelayHwnd)) {
        return m_hostRelayHwnd;
    }
    HINSTANCE hInst = GetModuleHandleW(nullptr);
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = &QuickLookWindow::hostRelayWndProc;
    wc.hInstance = hInst;
    wc.lpszClassName = kQuickLookHostRelayClass;
    RegisterClassExW(&wc);

    m_hostRelayHwnd = CreateWindowExW(
        0, kQuickLookHostRelayClass, L"", 0,
        0, 0, 0, 0,
        HWND_MESSAGE, nullptr, hInst, this);
    return m_hostRelayHwnd;
}

void QuickLookWindow::destroyHostRelayWindow() {
    if (m_hostRelayHwnd && IsWindow(m_hostRelayHwnd)) {
        if (m_hostWatchdogTimerActive) {
            KillTimer(m_hostRelayHwnd, kQuickLookHostWatchdogTimerId);
            m_hostWatchdogTimerActive = false;
        }
        DestroyWindow(m_hostRelayHwnd);
    }
    m_hostRelayHwnd = nullptr;
    m_hostWatchdogTimerActive = false;
}

void QuickLookWindow::updateHostWatchdogTimer() {
    if (!m_hostRelayHwnd || !IsWindow(m_hostRelayHwnd)) {
        m_hostWatchdogTimerActive = false;
        return;
    }
    const bool needTimer = m_nativePreviewHost.isActive() || m_videoHost.isActive();
    if (needTimer && !m_hostWatchdogTimerActive) {
        SetTimer(m_hostRelayHwnd, kQuickLookHostWatchdogTimerId, kQuickLookHostWatchdogIntervalMs, nullptr);
        m_hostWatchdogTimerActive = true;
    } else if (!needTimer && m_hostWatchdogTimerActive) {
        KillTimer(m_hostRelayHwnd, kQuickLookHostWatchdogTimerId);
        m_hostWatchdogTimerActive = false;
    }
}

void QuickLookWindow::syncVideoStateMirror() {
    const QuickLookVideoHostState snap = m_videoHost.snapshotState();
    {
        std::lock_guard<std::mutex> lock(m_videoStateMutex);
        m_videoStateMirror = snap;
    }
    m_gpuiMediaPlaying.store(snap.active && snap.playing, std::memory_order_release);
}

void QuickLookWindow::setOfficeNativeViewModeForHwnd(HWND hostHwnd, bool enabled, const std::wstring& filePath) {
    m_nativeOfficeModeEnabled = enabled;
    if (!enabled || !hostHwnd || !IsWindow(hostHwnd)) {
        m_gpuiNativeHostHwnd = nullptr;
        stopNativePreviewHost();
        return;
    }
    stopVideoPlayback();
    const auto probe = tools3000::common::safe_path::probePathSafe(normalizePreviewFilePath(filePath));
    if (!probe.isAccessibleFile()) {
        m_gpuiNativeHostHwnd = nullptr;
        stopNativePreviewHost();
        return;
    }
    const std::wstring norm = probe.resolvedPath;
    const std::string ext = extractLowerExtUtf8(std::filesystem::path(norm), false);
    if (!isNativeShellPreviewExtension(ext)) {
        m_gpuiNativeHostHwnd = nullptr;
        stopNativePreviewHost();
        return;
    }
    const std::wstring clsid = queryShellPreviewHandlerClsid(L"." + tools3000::core::WinUtils::utf8ToWstring(ext));
    if (clsid.empty()) {
        m_gpuiNativeHostHwnd = nullptr;
        stopNativePreviewHost();
        return;
    }
    HWND relayHwnd = ensureHostRelayWindow();
    if (!relayHwnd) {
        m_gpuiNativeHostHwnd = nullptr;
        stopNativePreviewHost();
        return;
    }
    m_gpuiNativeHostHwnd = hostHwnd;
    m_currentNativePreviewClsid = clsid;
    m_nativeOfficeAvailableForCurrent = true;
    RECT clientRc{};
    GetClientRect(hostHwnd, &clientRc);
    // dpi-ssot: physical-coord (GPUI logical viewport -> Win32 client px)
    const float scale = tools3000::core::dpi::scaleForWindow(hostHwnd);
    RECT localRc = m_hasNativeViewportRect
        ? RECT{
            scaleQuickLookLogicalPx(m_nativeViewportClientRect.left, scale),
            scaleQuickLookLogicalPx(m_nativeViewportClientRect.top, scale),
            scaleQuickLookLogicalPx(m_nativeViewportClientRect.right, scale),
            scaleQuickLookLogicalPx(m_nativeViewportClientRect.bottom, scale)
        }
        : RECT{
            clientRc.left + scaleQuickLookLogicalPx(2, scale),
            clientRc.top + scaleQuickLookLogicalPx(56, scale),
            clientRc.right - scaleQuickLookLogicalPx(2, scale),
            clientRc.bottom - scaleQuickLookLogicalPx(32, scale)
        };
    POINT tl{localRc.left, localRc.top};
    POINT br{localRc.right, localRc.bottom};
    ClientToScreen(hostHwnd, &tl);
    ClientToScreen(hostHwnd, &br);
    const RECT screenRc{tl.x, tl.y, br.x, br.y};
    (void)m_nativePreviewHost.startPreview(relayHwnd, norm, clsid, screenRc, isQuickLookDarkTheme(), hostHwnd);
    updateHostWatchdogTimer();
}

void QuickLookWindow::syncNativeHostViewportScreenRect(
    HWND ownerHwnd, int left, int top, int right, int bottom, bool visible) {
    if (ownerHwnd && IsWindow(ownerHwnd)) {
        m_gpuiNativeHostHwnd = ownerHwnd;
    }
    const RECT rc{left, top, right, bottom};
    if (m_nativePreviewHost.isActive()) {
        m_nativePreviewHost.syncScreenRect(rc, visible && m_nativeOfficeModeEnabled);
    }
    if (m_videoHost.isActive()) {
        m_videoHost.syncScreenRect(rc, visible);
    }
}

std::string QuickLookWindow::convertOfficeToPdfJson(const std::wstring& filePath) {
    const std::wstring norm = normalizePreviewFilePath(filePath);
    const OfficePdfConvertResult res = convertOfficeFileToCachedPdf(norm, 15000);
    json out = {
        {"ok", res.ok},
        {"unsupportedNoEngine", res.unsupportedNoEngine},
        {"encrypted", res.encrypted},
        {"timedOut", res.timedOut},
        {"fromCache", res.fromCache},
        {"engineName", res.engineName},
        {"pdfPath", tools3000::core::WinUtils::wstringToUtf8(res.pdfPath)},
        {"error", res.error}
    };
    if (res.ok && !res.pdfPath.empty()) {
        auto firstPage = tools3000::core::OfficeAndPdfPreview::renderPdfSinglePage(res.pdfPath, 0, 1440);
        if (firstPage.ok) {
            out["totalPageCount"] = firstPage.totalPageCount;
            out["firstPageDataUri"] = std::move(firstPage.pageDataUri);
        } else {
            out["ok"] = false;
            out["error"] = "pdf_render_failed";
        }
    }
    return out.dump(-1, ' ', false, json::error_handler_t::replace);
}

void QuickLookWindow::startVideoPlaybackForHwnd(
    HWND ownerHwnd,
    const std::wstring& filePath,
    const RECT& screenRect,
    bool autoPlay,
    uint32_t volumePct,
    bool muted) {
    stopNativePreviewHost();
    stopVideoPlayback();

    const auto probe = tools3000::common::safe_path::probePathSafe(normalizePreviewFilePath(filePath));
    if (!probe.isAccessibleFile()) {
        std::lock_guard<std::mutex> lock(m_videoStateMutex);
        m_videoStateMirror = QuickLookVideoHostState{};
        m_videoStateMirror.failed = true;
        return;
    }
    const std::wstring norm = probe.resolvedPath;
    HWND relayHwnd = ensureHostRelayWindow();
    if (!relayHwnd) return;

    const uint32_t sid = m_videoHost.startPlayback(
        relayHwnd, ownerHwnd, norm, screenRect, autoPlay, volumePct, muted);
    if (sid == 0) {
        std::lock_guard<std::mutex> lock(m_videoStateMutex);
        m_videoStateMirror = QuickLookVideoHostState{};
        m_videoStateMirror.failed = true;
    } else {
        syncVideoStateMirror();
    }
    updateHostWatchdogTimer();
}

void QuickLookWindow::stopVideoPlayback() {
    m_videoHost.stop();
    syncVideoStateMirror();
    updateHostWatchdogTimer();
}

void QuickLookWindow::controlVideoPlayback(
    const std::string& action, uint64_t seekMs, uint32_t volumePct, bool muted) {
    if (action == "play") {
        m_videoHost.play();
    } else if (action == "pause") {
        m_videoHost.pause();
    } else if (action == "toggle") {
        m_videoHost.togglePlayPause();
    } else if (action == "seek") {
        m_videoHost.seekMs(seekMs);
    } else if (action == "volume") {
        m_videoHost.setVolumePct(volumePct);
    } else if (action == "mute") {
        m_videoHost.setMuted(muted);
    } else if (action == "show") {
        m_videoHost.setVisible(true);
    } else if (action == "hide") {
        m_videoHost.setVisible(false);
    } else if (action == "stop") {
        stopVideoPlayback();
        return;
    }
    syncVideoStateMirror();
}

std::string QuickLookWindow::getVideoPlaybackStateJson() const {
    QuickLookVideoHostState snap{};
    {
        std::lock_guard<std::mutex> lock(m_videoStateMutex);
        snap = m_videoStateMirror;
    }
    json out = {
        {"sessionId", snap.sessionId},
        {"active", snap.active},
        {"ready", snap.ready},
        {"failed", snap.failed},
        {"ended", snap.ended},
        {"playing", snap.playing},
        {"muted", snap.muted},
        {"volumePct", snap.volumePct},
        {"positionMs", snap.positionMs},
        {"durationMs", snap.durationMs},
        {"videoWidth", snap.videoWidth},
        {"videoHeight", snap.videoHeight}
    };
    return out.dump();
}

bool QuickLookWindow::isOwnedByActiveNativeHost(HWND hwnd) const noexcept {
    return m_nativePreviewHost.isOwnedByActiveWorker(hwnd) ||
           m_videoHost.isOwnedByActiveWorker(hwnd);
}

QuickLookWindow& QuickLookWindow::instance() {
    static QuickLookWindow inst;
    return inst;
}

QuickLookWindow::~QuickLookWindow() {
    stopNativePreviewHost();
    stopVideoPlayback();
    destroyHostRelayWindow();
}

void QuickLookWindow::stopNativePreviewHost() {
    m_nativePreviewHost.stop();
    m_nativeOfficeModeEnabled = false;
    updateHostWatchdogTimer();
}

void QuickLookWindow::stepSiblingAsync(int delta) {
    if (delta == 0) return;
    NativeUiHostClient::gpuiInstance().sendCommand(
        "quicklook", "stepSibling", {{"delta", delta < 0 ? -1 : 1}});
}

void QuickLookWindow::show(const std::wstring& filePath, HINSTANCE /*hInstance*/) {
    const std::wstring normalizedPath = normalizePreviewFilePath(filePath);
    cancelPendingOfficePdfConversions();
    const bool wasAlreadyVisible = isVisible();
    // 在抢占前台焦点前捕获来源资源管理器/桌面根窗口，用于视图顺序对齐与切图高亮双向联动
    {
        std::lock_guard lock(m_explorerOrderMutex);
        if (!wasAlreadyVisible) {
            HWND explorerRoot = nullptr;
            bool isDesktop = false;
            const HWND prevFg = GetForegroundWindow();
            if (prevFg != getHwnd() && resolveExplorerOrDesktopRoot(prevFg, explorerRoot, isDesktop)) {
                m_sourceExplorerHwnd = explorerRoot;
            } else {
                m_sourceExplorerHwnd = nullptr;
            }
            m_cachedExplorerHwnd = nullptr;
            m_cachedExplorerTick = 0;
            m_cachedExplorerOrderedPaths.clear();
        } else if (m_sourceExplorerHwnd && !IsWindow(m_sourceExplorerHwnd)) {
            m_sourceExplorerHwnd = nullptr;
            m_cachedExplorerHwnd = nullptr;
            m_cachedExplorerTick = 0;
            m_cachedExplorerOrderedPaths.clear();
        }
    }

    {
        std::lock_guard lock(m_gpuiPathMutex);
        m_gpuiCurrentFilePath = normalizedPath;
    }
    m_gpuiVisible.store(true, std::memory_order_release);
    m_showTimeTick = GetTickCount64();

    auto& host = NativeUiHostClient::gpuiInstance();
    if (host.ensureConnected(4000)) {
        host.grantForegroundToHost();
        if (host.sendCommand("quicklook", "show", {
                {"path", tools3000::core::WinUtils::wstringToUtf8(normalizedPath)}
            })) {
            tools3000::core::StatsManager::instance().recordFeatureUsage("use_ql");
            return;
        }
    }
    m_gpuiVisible.store(false, std::memory_order_release);
    {
        std::lock_guard lock(m_gpuiPathMutex);
        m_gpuiCurrentFilePath.clear();
    }
}

void QuickLookWindow::previewFile(const std::wstring& filePath) {
    const std::wstring normalizedPath = normalizePreviewFilePath(filePath);
    cancelPendingOfficePdfConversions();
    stopNativePreviewHost();
    stopVideoPlayback();
    m_currentNativePreviewClsid.clear();
    m_nativeOfficeAvailableForCurrent = false;
    {
        std::lock_guard lock(m_gpuiPathMutex);
        m_gpuiCurrentFilePath = normalizedPath;
    }
    m_gpuiVisible.store(true, std::memory_order_release);
    m_showTimeTick = GetTickCount64();

    auto& host = NativeUiHostClient::gpuiInstance();
    if (host.ensureConnected(4000)) {
        if (host.sendCommand("quicklook", "preview", {
            {"path", tools3000::core::WinUtils::wstringToUtf8(normalizedPath)}
        })) {
            tools3000::core::StatsManager::instance().recordFeatureUsage("use_ql");
        }
    } else {
        m_gpuiVisible.store(false, std::memory_order_release);
    }
}

void QuickLookWindow::hide() {
    cancelPendingOfficePdfConversions();
    stopNativePreviewHost();
    stopVideoPlayback();
    m_gpuiNativeHostHwnd = nullptr;
    m_currentNativePreviewClsid.clear();
    m_nativeOfficeAvailableForCurrent = false;
    const bool wasGpuiVisible = m_gpuiVisible.exchange(false, std::memory_order_acq_rel);
    m_gpuiPinned.store(false, std::memory_order_release);
    m_gpuiMediaPlaying.store(false, std::memory_order_release);
    {
        std::lock_guard lock(m_gpuiPathMutex);
        m_gpuiCurrentFilePath.clear();
    }
    {
        std::lock_guard lock(m_explorerOrderMutex);
        m_sourceExplorerHwnd = nullptr;
        m_cachedExplorerHwnd = nullptr;
        m_cachedExplorerTick = 0;
        m_cachedExplorerOrderedPaths.clear();
    }
    if (wasGpuiVisible || NativeUiHostClient::gpuiInstance().isConnected()) {
        (void)NativeUiHostClient::gpuiInstance().sendCommand("quicklook", "hide", json::object());
    }
    // 若 GPUI 搜索窗仍可见，隐藏预览后归还前台焦点
    if (isGpuiSearchVisible()) {
        NativeUiHostClient::gpuiInstance().grantForegroundToHost();
        const HWND sh = gpuiSearchHwnd();
        if (sh && IsWindow(sh)) {
            SetForegroundWindow(sh);
        }
    }
}

bool QuickLookWindow::isVisible() const {
    if (!m_gpuiVisible.load(std::memory_order_acquire)) {
        return false;
    }
    const HWND gh = reinterpret_cast<HWND>(m_gpuiHwnd.load(std::memory_order_acquire));
    // 若 GPUI 句柄已回传且句柄有效，校验真实窗口可见态；句柄尚未回传的冷启瞬间以原子可见位为准
    if (gh != nullptr && IsWindow(gh)) {
        return IsWindowVisible(gh) != FALSE;
    }
    return true;
}

bool QuickLookWindow::isForegroundActive() const noexcept {
    if (!m_gpuiVisible.load(std::memory_order_acquire)) return false;
    const HWND gh = reinterpret_cast<HWND>(m_gpuiHwnd.load(std::memory_order_acquire));
    if (!gh || !IsWindow(gh) || !IsWindowVisible(gh)) return false;
    const HWND fg = GetForegroundWindow();
    return fg == gh || (fg != nullptr && IsChild(gh, fg));
}

void QuickLookWindow::destroy() {
    hide();
    destroyHostRelayWindow();
    m_gpuiHwnd.store(0, std::memory_order_release);
}

} // namespace tools3000::ui
