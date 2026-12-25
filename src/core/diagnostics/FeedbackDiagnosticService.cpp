#include "core/diagnostics/FeedbackDiagnosticService.h"
#include "core/diagnostics/FeedbackHistoryStore.h"
#include "core/crash/CrashSessionTracker.h"
#include "core/config/ConfigManager.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/plugin/PluginManager.h"
#include "core/update/UpdateChecker.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/WinUtils.h"
#include "core/Tools3000Version.h"

#include <windows.h>
#include <bcrypt.h>
#include <wincrypt.h>
#include <psapi.h>
#include <shellapi.h>
#include <shlobj.h>
#include <wincodec.h>
#include <winhttp.h>
#include <wrl/client.h>
#include <zlib.h>

#pragma comment(lib, "windowscodecs.lib")

#include <algorithm>
#include <array>
#include <chrono>
#include <cstdio>
#include <cstring>
#include <ctime>
#include <deque>
#include <fstream>
#include <iomanip>
#include <mutex>
#include <regex>
#include <sstream>

using json = nlohmann::json;

namespace tools3000::core {

namespace {

constexpr const char* kGitHubIssuesNewUrl = "https://github.com/yuan278501381/Tools3000/issues/new";

std::string trimAscii(std::string_view sv) {
    size_t start = 0;
    while (start < sv.size() &&
           (sv[start] == ' ' || sv[start] == '\t' || sv[start] == '\r' || sv[start] == '\n')) {
        ++start;
    }
    size_t end = sv.size();
    while (end > start &&
           (sv[end - 1] == ' ' || sv[end - 1] == '\t' || sv[end - 1] == '\r' || sv[end - 1] == '\n')) {
        --end;
    }
    return std::string(sv.substr(start, end - start));
}

std::string normalizeSubmitChannel(const std::string& raw) {
    const std::string lower = WinUtils::toLower(trimAscii(raw));
    if (lower == "relay") {
        return "relay";
    }
    return "github";
}

std::string normalizeFeedbackType(const std::string& raw) {
    const std::string lower = WinUtils::toLower(trimAscii(raw));
    if (lower == "bug" || lower == "feature" || lower == "performance" || lower == "other") {
        return lower;
    }
    return "bug";
}

std::string sanitizeRelayErrorCode(const std::string& raw) {
    std::string out;
    out.reserve((std::min)(raw.size(), static_cast<size_t>(64)));
    bool prevSep = false;
    for (unsigned char c : raw) {
        if ((c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c == '_' || c == '-' || c == '.') {
            out.push_back(static_cast<char>(c));
            prevSep = false;
        } else if (c >= 'A' && c <= 'Z') {
            out.push_back(static_cast<char>(c - 'A' + 'a'));
            prevSep = false;
        } else if (c == ' ' || c == '\t') {
            if (!out.empty() && !prevSep) {
                out.push_back('_');
                prevSep = true;
            }
        }
        if (out.size() >= 64u) break;
    }
    while (!out.empty() && out.back() == '_') {
        out.pop_back();
    }
    return out;
}

std::string resolveRelayFallbackReason(const std::string& respBody, DWORD statusCode) {
    if (!respBody.empty()) {
        const json parsed = json::parse(respBody, nullptr, false);
        if (parsed.is_object() && parsed.contains("error") && parsed["error"].is_string()) {
            const std::string code = sanitizeRelayErrorCode(parsed["error"].get<std::string>());
            if (!code.empty()) {
                return code;
            }
        }
    }
    if (statusCode == 0) {
        return "network_unavailable";
    }
    if (statusCode == 429) {
        return "rate_limited";
    }
    return "relay_http_" + std::to_string(statusCode);
}

std::string sha256Hex(const std::string& data) {
    BCRYPT_ALG_HANDLE hAlg = nullptr;
    BCRYPT_HASH_HANDLE hHash = nullptr;
    if (BCryptOpenAlgorithmProvider(&hAlg, BCRYPT_SHA256_ALGORITHM, nullptr, 0) != 0) return {};
    DWORD hashObjSize = 0, cbData = 0;
    BCryptGetProperty(hAlg, BCRYPT_OBJECT_LENGTH, reinterpret_cast<PUCHAR>(&hashObjSize), sizeof(DWORD), &cbData, 0);
    std::vector<BYTE> hashObj(hashObjSize);
    std::array<BYTE, 32> digest{};
    std::string hex;
    if (BCryptCreateHash(hAlg, &hHash, hashObj.data(), hashObjSize, nullptr, 0, 0) == 0) {
        if (BCryptHashData(hHash, reinterpret_cast<PUCHAR>(const_cast<char*>(data.data())),
                           static_cast<ULONG>(data.size()), 0) == 0 &&
            BCryptFinishHash(hHash, digest.data(), static_cast<ULONG>(digest.size()), 0) == 0) {
            static constexpr char kHex[] = "0123456789abcdef";
            hex.reserve(64);
            for (BYTE b : digest) {
                hex.push_back(kHex[(b >> 4) & 0x0F]);
                hex.push_back(kHex[b & 0x0F]);
            }
        }
        BCryptDestroyHash(hHash);
    }
    BCryptCloseAlgorithmProvider(hAlg, 0);
    return hex;
}

std::string urlEncodeComponent(const std::string& raw) {
    static constexpr char kHex[] = "0123456789ABCDEF";
    std::string out;
    out.reserve(raw.size() * 2);
    for (unsigned char c : raw) {
        if ((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') ||
            c == '-' || c == '_' || c == '.' || c == '~') {
            out.push_back(static_cast<char>(c));
        } else {
            out.push_back('%');
            out.push_back(kHex[(c >> 4) & 0x0F]);
            out.push_back(kHex[c & 0x0F]);
        }
    }
    return out;
}

std::string readTailLinesUtf8(const std::filesystem::path& filePath, size_t maxLines) {
    std::error_code ec;
    if (filePath.empty() || !std::filesystem::is_regular_file(filePath, ec)) {
        return {};
    }
    HANDLE h = CreateFileW(
        filePath.wstring().c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        nullptr);
    if (h == INVALID_HANDLE_VALUE) return {};

    LARGE_INTEGER sz{};
    std::string raw;
    bool truncatedFromHead = false;
    if (GetFileSizeEx(h, &sz) && sz.QuadPart > 0) {
        const uint64_t total = static_cast<uint64_t>(sz.QuadPart);
        const uint64_t window = (std::min)(total, static_cast<uint64_t>(512u * 1024u));
        truncatedFromHead = (total > window);
        LARGE_INTEGER pos{};
        pos.QuadPart = static_cast<LONGLONG>(total - window);
        if (SetFilePointerEx(h, pos, nullptr, FILE_BEGIN)) {
            raw.resize(static_cast<size_t>(window));
            DWORD got = 0;
            if (ReadFile(h, raw.data(), static_cast<DWORD>(window), &got, nullptr)) {
                raw.resize(got);
            } else {
                raw.clear();
            }
        }
    }
    CloseHandle(h);
    if (raw.empty()) return {};

    size_t start = 0;
    if (truncatedFromHead) {
        // 从文件中间窗口截断读入时，丢弃开头残缺的半行（避免跨 UTF-8 字符截断）
        const size_t firstNl = raw.find('\n');
        if (firstNl != std::string::npos && firstNl + 1 < raw.size()) {
            start = firstNl + 1;
        }
    }
    std::deque<std::string> lines;
    while (start < raw.size()) {
        size_t nl = raw.find('\n', start);
        if (nl == std::string::npos) nl = raw.size();
        std::string line = raw.substr(start, nl - start);
        if (!line.empty() && line.back() == '\r') line.pop_back();
        lines.push_back(WinUtils::sanitizeUtf8(line));
        if (lines.size() > maxLines) {
            lines.pop_front();
        }
        start = nl + 1;
    }

    std::ostringstream oss;
    for (size_t i = 0; i < lines.size(); ++i) {
        if (i > 0) oss << '\n';
        oss << lines[i];
    }
    return oss.str();
}

std::string queryWindowsBuildString() {
    using RtlGetVersionFn = LONG(WINAPI*)(PRTL_OSVERSIONINFOW);
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    if (ntdll) {
        auto* fn = reinterpret_cast<RtlGetVersionFn>(GetProcAddress(ntdll, "RtlGetVersion"));
        if (fn) {
            RTL_OSVERSIONINFOW vi{};
            vi.dwOSVersionInfoSize = sizeof(vi);
            if (fn(&vi) == 0) {
                return "Windows " + std::to_string(vi.dwMajorVersion) + "." +
                       std::to_string(vi.dwMinorVersion) + " (Build " +
                       std::to_string(vi.dwBuildNumber) + ")";
            }
        }
    }
    return "Windows (Unknown Build)";
}

std::string resolveEffectiveSupportedLocale(const std::string& configuredLang) {
    const UiLanguage resolved = UiI18n::isFollowSystemSetting(configuredLang)
        ? UiI18n::detectSystemLanguage()
        : UiI18n::parseLanguageTag(configuredLang);
    switch (resolved) {
        case UiLanguage::ZhCN: return "zh-CN";
        case UiLanguage::ZhTW: return "zh-TW";
        case UiLanguage::JaJP: return "ja";
        case UiLanguage::KoKR: return "ko";
        case UiLanguage::RuRU: return "ru";
        case UiLanguage::PtBR: return "pt-BR";
        case UiLanguage::EsES: return "es";
        case UiLanguage::DeDE: return "de";
        case UiLanguage::FrFR: return "fr";
        case UiLanguage::PlPL: return "pl";
        case UiLanguage::TrTR: return "tr";
        case UiLanguage::ViVN: return "vi";
        case UiLanguage::ItIT: return "it";
        case UiLanguage::IdID: return "id";
        case UiLanguage::ArSA: return "ar";
        case UiLanguage::EnUS:
        default:               return "en";
    }
}

std::string buildLocalizedPasteGuideMarkdown(const std::string& effectiveLocale) {
    if (effectiveLocale == "zh-CN") {
        return "> **[提示] 完整脱敏诊断包 .zip（已内置截图）已自动复制到剪贴板**：点击下方空白处直接按 **Ctrl+V** 即可一键上传附件！";
    }
    if (effectiveLocale == "zh-TW") {
        return "> **[提示] 完整去識別化診斷包 .zip（已內建截圖）已自動複製到剪貼簿**：點擊下方空白處直接按 **Ctrl+V** 即可一鍵上傳附件！";
    }
    if (effectiveLocale == "ja") {
        return "> **[ヒント] 匿名化済み診断パック .zip（スクリーンショット同梱）をクリップボードにコピーしました**：下の空欄で **Ctrl+V** を押すだけで添付できます！";
    }
    if (effectiveLocale == "ko") {
        return "> **[팁] 비식별화된 진단 패키지 .zip(스크린샷 포함)이 클립보드에 복사되었습니다**: 아래 빈칸에서 **Ctrl+V**를 누르면 바로 첨부됩니다!";
    }
    if (effectiveLocale == "ru") {
        return "> **[Подсказка] Обезличенный диагностический архив .zip (включая скриншот) скопирован в буфер обмена** — нажмите **Ctrl+V** ниже для мгновенной загрузки!";
    }
    if (effectiveLocale == "pt-BR") {
        return "> **[Dica] O pacote de diagnóstico anonimizado .zip (com a captura incluída) foi copiado para a área de transferência** — clique abaixo e pressione **Ctrl+V** para anexar!";
    }
    if (effectiveLocale == "es") {
        return "> **[Consejo] El paquete de diagnóstico anonimizado .zip (con la captura incluida) está en el portapapeles** — haz clic abajo y pulsa **Ctrl+V** para adjuntarlo!";
    }
    if (effectiveLocale == "de") {
        return "> **[Tipp] Das anonymisierte Diagnosepaket .zip (inkl. Screenshot) wurde in die Zwischenablage kopiert** — klicke unten und drücke **Ctrl+V**, um es sofort anzuhängen!";
    }
    if (effectiveLocale == "fr") {
        return "> **[Astuce] Le pack de diagnostic anonymisé .zip (capture d'écran incluse) a été copié dans le presse-papiers** — cliquez ci-dessous et appuyez sur **Ctrl+V** pour le joindre immédiatement !";
    }
    if (effectiveLocale == "pl") {
        return "> **[Wskazówka] Zanonimizowany pakiet diagnostyczny .zip (ze zrzutem ekranu) został skopiowany do schowka** — kliknij poniżej i naciśnij **Ctrl+V**, aby go od razu dołączyć!";
    }
    if (effectiveLocale == "tr") {
        return "> **[İpucu] Anonimleştirilmiş tanılama paketi .zip (ekran görüntüsü dahil) panoya kopyalandı** — aşağıya tıklayıp **Ctrl+V** tuşlarına basarak anında ekleyin!";
    }
    if (effectiveLocale == "vi") {
        return "> **[Mẹo] Gói chẩn đoán đã ẩn danh .zip (kèm ảnh chụp màn hình) đã được sao chép vào bảng nhớ tạm** — nhấp vào bên dưới và nhấn **Ctrl+V** để đính kèm ngay!";
    }
    if (effectiveLocale == "it") {
        return "> **[Suggerimento] Il pacchetto diagnostico anonimizzato .zip (con screenshot incluso) è stato copiato negli appunti** — fai clic qui sotto e premi **Ctrl+V** per allegarlo subito!";
    }
    if (effectiveLocale == "id") {
        return "> **[Tips] Paket diagnostik teranonimisasi .zip (termasuk tangkapan layar) telah disalin ke papan klip** — klik di bawah dan tekan **Ctrl+V** untuk langsung melampirkannya!";
    }
    if (effectiveLocale == "ar") {
        return "> **[تلميح] تم نسخ حزمة التشخيص مجهولة الهوية .zip (مع لقطة الشاشة المرفقة) إلى الحافظة** — انقر أدناه واضغط **Ctrl+V** لإرفاقها فورا!";
    }
    return "> **[Tip] The redacted diagnostic .zip (with screenshot bundled inside) has been copied to your clipboard** — click below and press **Ctrl+V** to attach it instantly!";
}

// 将原始单行日志无损浓缩为紧凑格式 (去掉重复年月日、tid 与内部 17 位 TraceID，单行信息密度提升 2.4 倍)
std::string compactDiagnosticLogLine(std::string_view line) {
    // 典型格式: [2026-11-24 15:09:37.028] [info] [tid:40772] [20261124-150937-03CF] 内容...
    std::string_view cur = line;
    std::string timePart;
    if (cur.size() >= 25 && cur[0] == '[' && cur[11] == ' ' && cur[24] == ']') {
        timePart = std::string(cur.substr(12, 12)); // HH:MM:SS.mmm
        cur.remove_prefix(25);
        while (!cur.empty() && cur.front() == ' ') cur.remove_prefix(1);
    }
    std::string levelShort = "I";
    if (!cur.empty() && cur.front() == '[') {
        const size_t close = cur.find(']');
        if (close != std::string_view::npos && close <= 12) {
            const std::string_view lvl = cur.substr(1, close - 1);
            if (lvl.find("err") != std::string_view::npos || lvl.find("crit") != std::string_view::npos) levelShort = "E";
            else if (lvl.find("warn") != std::string_view::npos) levelShort = "W";
            else if (lvl.find("debug") != std::string_view::npos) levelShort = "D";
            else if (lvl.find("trace") != std::string_view::npos) levelShort = "T";
            cur.remove_prefix(close + 1);
            while (!cur.empty() && cur.front() == ' ') cur.remove_prefix(1);
        }
    }
    // 跳过可选的 [tid:xxxx] 与 [YYYYMMDD-HHMMSS-XXXX]
    for (int skip = 0; skip < 2; ++skip) {
        if (!cur.empty() && cur.front() == '[') {
            const size_t close = cur.find(']');
            if (close != std::string_view::npos && close <= 24) {
                const std::string_view tag = cur.substr(1, close - 1);
                if (tag.rfind("tid:", 0) == 0 || (tag.size() >= 15 && tag[8] == '-')) {
                    cur.remove_prefix(close + 1);
                    while (!cur.empty() && cur.front() == ' ') cur.remove_prefix(1);
                    continue;
                }
            }
        }
        break;
    }
    if (!timePart.empty()) {
        return timePart + " [" + levelShort + "] " + std::string(cur);
    }
    return std::string(line);
}

void splitLinesAndExtractAlerts(
    const std::string& logText,
    std::vector<std::string>& outAllCompactLines,
    std::vector<std::string>& outAlertLines) {
    outAllCompactLines.clear();
    outAlertLines.clear();
    size_t pos = 0;
    while (pos < logText.size()) {
        size_t nl = logText.find('\n', pos);
        if (nl == std::string::npos) nl = logText.size();
        std::string_view line(logText.data() + pos, nl - pos);
        if (!line.empty() && line.back() == '\r') line.remove_suffix(1);
        if (!line.empty()) {
            const bool isAlert =
                line.find("[warning]") != std::string_view::npos ||
                line.find("[warn]") != std::string_view::npos ||
                line.find("[error]") != std::string_view::npos ||
                line.find("[critical]") != std::string_view::npos;
            const bool isHighFreqTraceNoise =
                !isAlert && (
                    line.find("[trace]") != std::string_view::npos ||
                    line.find("MouseActivityEvent") != std::string_view::npos);
            if (isHighFreqTraceNoise) {
                pos = nl + 1;
                continue;
            }
            std::string compact = compactDiagnosticLogLine(line);
            if (isAlert) {
                outAlertLines.push_back(compact);
            }
            outAllCompactLines.push_back(std::move(compact));
        }
        pos = nl + 1;
    }
}

json collectSanitizedEnvironmentSnapshot() {
    json monitors = json::array();
    EnumDisplayMonitors(
        nullptr, nullptr,
        [](HMONITOR hMon, HDC, LPRECT, LPARAM lp) -> BOOL {
            auto* arr = reinterpret_cast<json*>(lp);
            MONITORINFO mi{};
            mi.cbSize = sizeof(mi);
            if (GetMonitorInfoW(hMon, &mi)) {
                const unsigned dpi = tools3000::core::dpi::effectiveDpiForMonitor(hMon);
                arr->push_back({
                    {"width", mi.rcMonitor.right - mi.rcMonitor.left},
                    {"height", mi.rcMonitor.bottom - mi.rcMonitor.top},
                    {"dpi", dpi},
                    {"scalePercent", static_cast<int>(std::lround(tools3000::core::dpi::scaleForDpi(dpi) * 100.0f))},
                    {"primary", (mi.dwFlags & MONITORINFOF_PRIMARY) != 0}
                });
            }
            return TRUE;
        },
        reinterpret_cast<LPARAM>(&monitors));

    PROCESS_MEMORY_COUNTERS_EX pmc{};
    pmc.cb = sizeof(pmc);
    uint64_t wsMb = 0;
    uint64_t privMb = 0;
    if (GetProcessMemoryInfo(GetCurrentProcess(), reinterpret_cast<PROCESS_MEMORY_COUNTERS*>(&pmc), sizeof(pmc))) {
        wsMb = pmc.WorkingSetSize / (1024ull * 1024ull);
        privMb = pmc.PrivateUsage / (1024ull * 1024ull);
    }

    json enabledPlugins = json::array();
    for (const auto& ps : PluginManager::instance().getPluginStatuses()) {
        if (ps.enabled || ps.active) {
            enabledPlugins.push_back(ps.id + (ps.active ? ":active" : ":enabled"));
        }
    }

#if defined(_M_ARM64)
    const char* arch = "ARM64";
#elif defined(_M_X64)
    const char* arch = "x64";
#else
    const char* arch = "x86";
#endif

    auto& cfg = ConfigManager::instance();
    const std::string cfgLang = cfg.get<std::string>("/general/language", "auto");
    const std::string effectiveLocale = resolveEffectiveSupportedLocale(cfgLang);
    std::string activeCustomLangPack;
    if (const std::string activePackId = UiI18n::getActiveCustomPackId(); !activePackId.empty()) {
        UiLanguage matchedOfficial = UiLanguage::EnUS;
        if (UiI18n::tryParseOfficialLanguageTag(activePackId, matchedOfficial)) {
            activeCustomLangPack = UiI18n::toCanonicalTag(matchedOfficial);
        } else {
            activeCustomLangPack = "custom:" + activePackId;
        }
    }

    size_t hotkeyTotal = 0;
    size_t hotkeyConflicts = 0;
    for (const auto& hk : HotkeyManager::instance().getAllHotkeys()) {
        ++hotkeyTotal;
        if (hk.conflict) ++hotkeyConflicts;
    }

    const std::string appVer = UpdateChecker::currentVersion();
    const bool isPreRel = UpdateChecker::isPreReleaseVersion(appVer);
    const bool receiveBeta = cfg.get<bool>("/general/receiveBetaUpdates", false);

    json snapshot = {
        {"appVersion", appVer},
        {"updateChannel", receiveBeta ? "beta" : "stable"},
        {"isPreRelease", isPreRel},
        {"arch", arch},
        {"portableMode", UpdateChecker::isPortableDirectory(WinUtils::getExeDirectory())},
        {"elevated", WinUtils::isCurrentProcessElevated()},
        {"os", queryWindowsBuildString()},
        {"language", cfgLang},
        {"effectiveLocale", effectiveLocale},
        {"theme", cfg.get<std::string>("/general/theme", "system")},
        {"monitors", std::move(monitors)},
        {"enabledPlugins", std::move(enabledPlugins)},
        {"hotkeys", {{"total", hotkeyTotal}, {"conflicts", hotkeyConflicts}}},
        {"hostMemoryMb", {{"workingSet", wsMb}, {"private", privMb}}}
    };
    if (!activeCustomLangPack.empty()) {
        snapshot["activeCustomLanguagePack"] = std::move(activeCustomLangPack);
    }
    return snapshot;
}

// 轻量零依赖标准 ZIP 写入器 (STORE + zlib crc32)
bool writeSimpleStoreZip(const std::filesystem::path& zipPath,
                         const std::vector<std::pair<std::string, std::string>>& entries) {
    struct CdRec {
        std::string name;
        uint32_t crc = 0;
        uint32_t size = 0;
        uint32_t localOffset = 0;
    };

    std::string out;
    out.reserve(128 * 1024);
    auto appendLe16 = [&](uint16_t v) {
        out.push_back(static_cast<char>(v & 0xFFu));
        out.push_back(static_cast<char>((v >> 8) & 0xFFu));
    };
    auto appendLe32 = [&](uint32_t v) {
        out.push_back(static_cast<char>(v & 0xFFu));
        out.push_back(static_cast<char>((v >> 8) & 0xFFu));
        out.push_back(static_cast<char>((v >> 16) & 0xFFu));
        out.push_back(static_cast<char>((v >> 24) & 0xFFu));
    };

    std::vector<CdRec> cds;
    cds.reserve(entries.size());
    for (const auto& [name, content] : entries) {
        const uint32_t localOff = static_cast<uint32_t>(out.size());
        const uint32_t crc = static_cast<uint32_t>(
            crc32(0L, reinterpret_cast<const Bytef*>(content.data()), static_cast<uInt>(content.size())));
        const uint32_t sz = static_cast<uint32_t>(content.size());

        appendLe32(0x04034b50u);  // Local file header
        appendLe16(20);           // version needed
        appendLe16(0x0800u);      // UTF-8 filename flag
        appendLe16(0);            // STORE
        appendLe16(0);            // mod time
        appendLe16(0);            // mod date
        appendLe32(crc);
        appendLe32(sz);
        appendLe32(sz);
        appendLe16(static_cast<uint16_t>(name.size()));
        appendLe16(0);            // extra len
        out.append(name);
        out.append(content);
        cds.push_back({name, crc, sz, localOff});
    }

    const uint32_t cdOffset = static_cast<uint32_t>(out.size());
    for (const auto& r : cds) {
        appendLe32(0x02014b50u);  // Central directory header
        appendLe16(20);
        appendLe16(20);
        appendLe16(0x0800u);
        appendLe16(0);
        appendLe16(0);
        appendLe16(0);
        appendLe32(r.crc);
        appendLe32(r.size);
        appendLe32(r.size);
        appendLe16(static_cast<uint16_t>(r.name.size()));
        appendLe16(0);
        appendLe16(0);
        appendLe16(0);
        appendLe16(0);
        appendLe32(0);
        appendLe32(r.localOffset);
        out.append(r.name);
    }
    const uint32_t cdSize = static_cast<uint32_t>(out.size()) - cdOffset;

    appendLe32(0x06054b50u);      // EOCD
    appendLe16(0);
    appendLe16(0);
    appendLe16(static_cast<uint16_t>(cds.size()));
    appendLe16(static_cast<uint16_t>(cds.size()));
    appendLe32(cdSize);
    appendLe32(cdOffset);
    appendLe16(0);

    std::error_code ec;
    std::filesystem::create_directories(zipPath.parent_path(), ec);
    return WinUtils::atomicWriteFileWithFlush(zipPath.wstring(), out);
}

std::string encodeBase64Payload(const uint8_t* data, size_t size) {
    if (!data || size == 0) return {};
    DWORD outLen = 0;
    if (!CryptBinaryToStringA(data, static_cast<DWORD>(size),
                              CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF, nullptr, &outLen) ||
        outLen == 0) {
        return {};
    }
    std::string out(outLen, '\0');
    if (!CryptBinaryToStringA(data, static_cast<DWORD>(size),
                              CRYPT_STRING_BASE64 | CRYPT_STRING_NOCRLF, out.data(), &outLen)) {
        return {};
    }
    while (!out.empty() && out.back() == '\0') {
        out.pop_back();
    }
    return out;
}

std::string readLatestCrashSummaryUtf8() {
    std::error_code ec;
    const std::filesystem::path appData = WinUtils::getAppDataDirectory();
    const std::array<std::filesystem::path, 2> crashDirs = {
        appData / L"crashes",
        appData / L"crashdumps"
    };

    std::filesystem::path newestPath;
    std::filesystem::file_time_type newestTime{};
    bool found = false;
    const auto now = std::filesystem::file_time_type::clock::now();
    constexpr auto kMaxCrashAge = std::chrono::hours(24 * 7);

    for (const auto& crashDir : crashDirs) {
        ec.clear();
        if (!std::filesystem::is_directory(crashDir, ec) || ec) {
            continue;
        }
        for (const auto& entry : std::filesystem::directory_iterator(crashDir, ec)) {
            if (ec) break;
            if (!entry.is_regular_file(ec) || ec) continue;
            const std::string ext = WinUtils::toLower(WinUtils::wstringToUtf8(entry.path().extension().wstring()));
            if (ext != ".txt") continue;
            const auto mtime = entry.last_write_time(ec);
            if (ec) continue;
            if (now > mtime && (now - mtime) > kMaxCrashAge) continue;
            if (!found || mtime > newestTime) {
                newestTime = mtime;
                newestPath = entry.path();
                found = true;
            }
        }
    }
    if (!found || newestPath.empty()) return {};

    std::ifstream ifs(newestPath, std::ios::binary);
    if (!ifs) return {};
    constexpr size_t kMaxRawReadBytes = 32u * 1024u;
    constexpr size_t kMaxCrashUtf8Bytes = 16u * 1024u;
    std::string buf(kMaxRawReadBytes, '\0');
    ifs.read(buf.data(), static_cast<std::streamsize>(buf.size()));
    const auto got = static_cast<size_t>(ifs.gcount());
    buf.resize(got);
    if (buf.empty()) return {};
    const std::string decoded = CrashSessionTracker::decodeCrashReportBytesToUtf8(buf);
    if (decoded.empty()) return {};
    return WinUtils::truncateUtf8Head(decoded, kMaxCrashUtf8Bytes);
}

std::string buildCompactTailExcerptKeepingHeader(const std::string& fullText, size_t maxBytes) {
    if (fullText.size() <= maxBytes) {
        return fullText;
    }
    const size_t markerPos = fullText.find(CrashSessionTracker::kBreadcrumbLogMarker);
    if (markerPos != std::string::npos) {
        size_t headerEnd = fullText.find('\n', markerPos);
        if (headerEnd != std::string::npos && headerEnd + 1 < fullText.size()) {
            ++headerEnd;
            const std::string header = fullText.substr(0, headerEnd);
            const std::string body = fullText.substr(headerEnd);
            const std::string elided = "...(earlier lines omitted)...\n";
            if (header.size() + elided.size() + 64u < maxBytes) {
                const size_t tailBudget = maxBytes - header.size() - elided.size();
                return header + elided + WinUtils::truncateUtf8Tail(body, tailBudget, /*alignToLineStart=*/true);
            }
        }
    }
    return WinUtils::truncateUtf8Tail(fullText, maxBytes, /*alignToLineStart=*/true);
}

std::string decodeBase64Payload(std::string_view b64) {
    if (b64.empty()) return {};
    DWORD outLen = 0;
    if (!CryptStringToBinaryA(b64.data(), static_cast<DWORD>(b64.size()),
                              CRYPT_STRING_BASE64, nullptr, &outLen, nullptr, nullptr) || outLen == 0) {
        return {};
    }
    std::string out(outLen, '\0');
    if (!CryptStringToBinaryA(b64.data(), static_cast<DWORD>(b64.size()),
                              CRYPT_STRING_BASE64, reinterpret_cast<BYTE*>(out.data()), &outLen, nullptr, nullptr)) {
        return {};
    }
    out.resize(outLen);
    return out;
}

struct DecodedScreenshotAttachment {
    std::string displayName;
    std::string zipEntryName;
    std::string ext;
    std::string mimeType;
    std::string kind;           ///< "image" | "clip"
    double durationSec = 0.0;
    std::string rawBytes;
    std::string dataUri;
};

std::string resolveFeedbackMediaMimeByExt(std::string_view ext) {
    if (ext == ".png") return "image/png";
    if (ext == ".jpg" || ext == ".jpeg") return "image/jpeg";
    if (ext == ".webp") return "image/webp";
    if (ext == ".gif") return "image/gif";
    if (ext == ".mp4") return "video/mp4";
    if (ext == ".webm") return "video/webm";
    return {};
}

bool isFeedbackClipMime(std::string_view mime) noexcept {
    return mime == "image/gif" || mime == "video/mp4" || mime == "video/webm";
}

bool isAnimatedWebpPayload(const uint8_t* data, size_t len) noexcept {
    if (!data || len < 30u) return false;
    if (std::memcmp(data, "RIFF", 4) != 0 || std::memcmp(data + 8, "WEBP", 4) != 0) return false;
    if (std::memcmp(data + 12, "VP8X", 4) == 0 && (data[20] & 0x02u) != 0u) return true;
    size_t off = 12u;
    const size_t limit = (std::min)(len - 8u, static_cast<size_t>(4096u));
    while (off <= limit) {
        if (std::memcmp(data + off, "ANIM", 4) == 0) return true;
        const uint32_t sz = static_cast<uint32_t>(data[off + 4]) |
                            (static_cast<uint32_t>(data[off + 5]) << 8) |
                            (static_cast<uint32_t>(data[off + 6]) << 16) |
                            (static_cast<uint32_t>(data[off + 7]) << 24);
        const size_t next = off + 8u + static_cast<size_t>(sz) + static_cast<size_t>(sz & 1u);
        if (next <= off) break;
        off = next;
    }
    return false;
}

bool matchesFeedbackMediaMagic(std::string_view mime, const uint8_t* data, size_t len) noexcept {
    if (!data || len == 0) return false;
    if (mime == "image/png") {
        return len >= 8u &&
               data[0] == 0x89 && data[1] == 0x50 && data[2] == 0x4E && data[3] == 0x47 &&
               data[4] == 0x0D && data[5] == 0x0A && data[6] == 0x1A && data[7] == 0x0A;
    }
    if (mime == "image/jpeg") {
        return len >= 3u && data[0] == 0xFF && data[1] == 0xD8 && data[2] == 0xFF;
    }
    if (mime == "image/webp") {
        return len >= 12u &&
               data[0] == 0x52 && data[1] == 0x49 && data[2] == 0x46 && data[3] == 0x46 &&
               data[8] == 0x57 && data[9] == 0x45 && data[10] == 0x42 && data[11] == 0x50;
    }
    if (mime == "image/gif") {
        return len >= 6u &&
               data[0] == 0x47 && data[1] == 0x49 && data[2] == 0x46 && data[3] == 0x38 &&
               (data[4] == 0x37 || data[4] == 0x39) && data[5] == 0x61;
    }
    if (mime == "video/mp4") {
        if (len < 12u) return false;
        if (data[4] != 0x66 || data[5] != 0x74 || data[6] != 0x79 || data[7] != 0x70) {
            return false;
        }
        const uint32_t boxSize = (static_cast<uint32_t>(data[0]) << 24) |
                                 (static_cast<uint32_t>(data[1]) << 16) |
                                 (static_cast<uint32_t>(data[2]) << 8) |
                                 static_cast<uint32_t>(data[3]);
        if (boxSize == 1u) return len >= 16u;
        return boxSize == 0u || (boxSize >= 8u && boxSize <= len);
    }
    if (mime == "video/webm") {
        return len >= 4u && data[0] == 0x1A && data[1] == 0x45 && data[2] == 0xDF && data[3] == 0xA3;
    }
    return false;
}

std::string detectMimeFromDataUriHeader(std::string_view header) {
    std::string lower(header);
    std::transform(lower.begin(), lower.end(), lower.begin(), [](unsigned char c) {
        return static_cast<char>(std::tolower(c));
    });
    if (lower.find("video/mp4") != std::string::npos) return "video/mp4";
    if (lower.find("video/webm") != std::string::npos) return "video/webm";
    if (lower.find("image/gif") != std::string::npos) return "image/gif";
    if (lower.find("jpeg") != std::string::npos || lower.find("jpg") != std::string::npos) return "image/jpeg";
    if (lower.find("webp") != std::string::npos) return "image/webp";
    return "image/png";
}

std::string detectImageExtFromDataUriHeader(std::string_view header) {
    const std::string mime = detectMimeFromDataUriHeader(header);
    if (mime == "video/mp4") return ".mp4";
    if (mime == "video/webm") return ".webm";
    if (mime == "image/gif") return ".gif";
    if (mime == "image/jpeg") return ".jpg";
    if (mime == "image/webp") return ".webp";
    return ".png";
}

std::string sanitizeAttachmentDisplayName(const std::string& rawName, const std::string& fallbackName) {
    if (rawName.empty()) return fallbackName;
    std::string leaf = rawName;
    if (const size_t slash = leaf.find_last_of("\\/"); slash != std::string::npos) {
        leaf = leaf.substr(slash + 1u);
    }
    std::string cleaned;
    cleaned.reserve(leaf.size());
    for (unsigned char c : leaf) {
        if (c < 0x20u || c == '"' || c == '<' || c == '>' || c == '|' || c == '*' || c == '?' || c == ':') {
            continue;
        }
        cleaned.push_back(static_cast<char>(c));
    }
    cleaned = WinUtils::sanitizeUtf8(cleaned);
    if (cleaned.empty()) return fallbackName;
    return WinUtils::truncateUtf8Head(cleaned, 120u);
}

std::string formatHumanByteSize(size_t bytes) {
    std::ostringstream oss;
    oss << std::fixed << std::setprecision(1);
    if (bytes >= 1024u * 1024u) {
        oss << (static_cast<double>(bytes) / (1024.0 * 1024.0)) << " MB";
    } else if (bytes >= 1024u) {
        oss << (static_cast<double>(bytes) / 1024.0) << " KB";
    } else {
        oss << bytes << " B";
    }
    return oss.str();
}

std::vector<DecodedScreenshotAttachment> collectDecodedScreenshots(const FeedbackSubmissionInput& input) {
    std::vector<DecodedScreenshotAttachment> out;
    size_t totalBytes = 0;
    size_t imageCount = 0;
    size_t clipCount = 0;

    if (!input.screenshots.empty()) {
        const size_t limit = (std::min)(input.screenshots.size(), FeedbackDiagnosticService::kMaxMediaAttachments);
        out.reserve(limit);
        for (size_t i = 0; i < input.screenshots.size() && out.size() < FeedbackDiagnosticService::kMaxMediaAttachments; ++i) {
            const auto& att = input.screenshots[i];
            if (att.dataUri.empty()) continue;
            const size_t comma = att.dataUri.find(',');
            if (comma == std::string::npos) continue;
            const std::string header = att.dataUri.substr(0, comma);
            const std::string mime = detectMimeFromDataUriHeader(header);
            const bool isClip = isFeedbackClipMime(mime) || WinUtils::toLower(att.kind) == "clip";
            if (isClip && clipCount >= FeedbackDiagnosticService::kMaxClipAttachments) continue;
            if (!isClip && imageCount >= FeedbackDiagnosticService::kMaxScreenshotAttachments) continue;

            std::string decoded = decodeBase64Payload(std::string_view(att.dataUri).substr(comma + 1u));
            const size_t singleLimit = isClip
                ? FeedbackDiagnosticService::kMaxClipAttachmentBytes
                : FeedbackDiagnosticService::kMaxScreenshotAttachmentBytes;
            if (decoded.empty() ||
                decoded.size() > singleLimit ||
                totalBytes + decoded.size() > FeedbackDiagnosticService::kMaxTotalMediaBytes) {
                continue;
            }
            if (!matchesFeedbackMediaMagic(
                    mime, reinterpret_cast<const uint8_t*>(decoded.data()), decoded.size())) {
                continue;
            }
            const std::string ext = detectImageExtFromDataUriHeader(header);
            const std::string zipName = isClip
                ? ("clip_" + std::to_string(clipCount + 1u) + ext)
                : ("screenshot_" + std::to_string(imageCount + 1u) + ext);
            if (isClip) ++clipCount;
            else ++imageCount;
            totalBytes += decoded.size();
            out.push_back(DecodedScreenshotAttachment{
                sanitizeAttachmentDisplayName(att.name, zipName),
                zipName,
                ext,
                mime,
                isClip ? "clip" : "image",
                att.durationSec,
                std::move(decoded),
                att.dataUri
            });
        }
        return out;
    }

    // 100% 向下兼容旧单字段 screenshotDataUri / screenshotPath（单图仍保留 screenshot.<ext> ZIP 命名）
    if (!input.screenshotDataUri.empty()) {
        const size_t comma = input.screenshotDataUri.find(',');
        if (comma != std::string::npos) {
            const std::string header = input.screenshotDataUri.substr(0, comma);
            const std::string mime = detectMimeFromDataUriHeader(header);
            std::string decoded = decodeBase64Payload(
                std::string_view(input.screenshotDataUri).substr(comma + 1u));
            if (!decoded.empty() && decoded.size() <= FeedbackDiagnosticService::kMaxTotalMediaBytes) {
                const std::string ext = detectImageExtFromDataUriHeader(header);
                const bool isClip = isFeedbackClipMime(mime);
                const std::string zipName = (isClip ? "clip" : "screenshot") + ext;
                out.push_back(DecodedScreenshotAttachment{
                    zipName, zipName, ext, mime, isClip ? "clip" : "image", 0.0,
                    std::move(decoded), input.screenshotDataUri
                });
            }
        }
    } else if (!input.screenshotPath.empty()) {
        const std::filesystem::path imgPath = WinUtils::utf8ToPath(input.screenshotPath);
        std::error_code ec;
        if (std::filesystem::is_regular_file(imgPath, ec)) {
            const auto sz = std::filesystem::file_size(imgPath, ec);
            if (!ec && sz > 0 && sz <= FeedbackDiagnosticService::kMaxTotalMediaBytes) {
                std::ifstream ifs(imgPath, std::ios::binary);
                if (ifs) {
                    std::string imgBytes((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
                    std::string ext = WinUtils::toLower(WinUtils::wstringToUtf8(imgPath.extension().wstring()));
                    if (ext.empty()) ext = ".png";
                    std::string mime = resolveFeedbackMediaMimeByExt(ext);
                    if (mime.empty()) mime = "image/png";
                    const bool isClip = isFeedbackClipMime(mime);
                    const std::string zipName = (isClip ? "clip" : "screenshot") + ext;
                    const std::string b64 = encodeBase64Payload(
                        reinterpret_cast<const uint8_t*>(imgBytes.data()), imgBytes.size());
                    const std::string dataUri = b64.empty() ? std::string{} : ("data:" + mime + ";base64," + b64);
                    out.push_back(DecodedScreenshotAttachment{
                        sanitizeAttachmentDisplayName(WinUtils::wstringToUtf8(imgPath.filename().wstring()), zipName),
                        zipName,
                        ext,
                        mime,
                        isClip ? "clip" : "image",
                        0.0,
                        std::move(imgBytes),
                        dataUri
                    });
                }
            }
        }
    }
    return out;
}

bool postJsonToRelayEndpoint(const std::string& endpointUrl,
                             const std::string& powNonce,
                             const std::string& powChallenge,
                             const std::string& jsonBody,
                             std::string& outResponseBody,
                             DWORD& outStatusCode) {
    outResponseBody.clear();
    outStatusCode = 0;
    const std::wstring wUrl = WinUtils::utf8ToWstring(endpointUrl);
    if (wUrl.rfind(L"https://", 0) != 0) return false;

    URL_COMPONENTSW uc{};
    uc.dwStructSize = sizeof(uc);
    wchar_t host[256]{};
    wchar_t path[1024]{};
    uc.lpszHostName = host;
    uc.dwHostNameLength = static_cast<DWORD>(std::size(host));
    uc.lpszUrlPath = path;
    uc.dwUrlPathLength = static_cast<DWORD>(std::size(path));
    if (!WinHttpCrackUrl(wUrl.c_str(), 0, 0, &uc)) return false;

    HINTERNET hSession = WinHttpOpen(L"Tools3000-Feedback/1.0",
                                     WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                                     WINHTTP_NO_PROXY_NAME, WINHTTP_NO_PROXY_BYPASS, 0);
    if (!hSession) return false;
    WinHttpSetTimeouts(hSession, 5000, 10000, 30000, 35000);

    HINTERNET hConnect = WinHttpConnect(hSession, host, uc.nPort, 0);
    if (!hConnect) {
        WinHttpCloseHandle(hSession);
        return false;
    }

    HINTERNET hReq = WinHttpOpenRequest(
        hConnect, L"POST", path[0] ? path : L"/", nullptr,
        WINHTTP_NO_REFERER, WINHTTP_DEFAULT_ACCEPT_TYPES, WINHTTP_FLAG_SECURE);
    if (!hReq) {
        WinHttpCloseHandle(hConnect);
        WinHttpCloseHandle(hSession);
        return false;
    }

    const std::wstring headers =
        L"Content-Type: application/json; charset=utf-8\r\n"
        L"X-Tools3000-Pow-Challenge: " + WinUtils::utf8ToWstring(powChallenge) + L"\r\n"
        L"X-Tools3000-Pow-Nonce: " + WinUtils::utf8ToWstring(powNonce) + L"\r\n";

    bool ok = false;
    if (WinHttpSendRequest(hReq, headers.c_str(), static_cast<DWORD>(headers.size()),
                           const_cast<char*>(jsonBody.data()), static_cast<DWORD>(jsonBody.size()),
                           static_cast<DWORD>(jsonBody.size()), 0) &&
        WinHttpReceiveResponse(hReq, nullptr)) {
        DWORD statusSize = sizeof(outStatusCode);
        WinHttpQueryHeaders(hReq, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                            WINHTTP_HEADER_NAME_BY_INDEX, &outStatusCode, &statusSize, WINHTTP_NO_HEADER_INDEX);
        DWORD avail = 0;
        while (WinHttpQueryDataAvailable(hReq, &avail) && avail > 0) {
            std::string chunk(avail, '\0');
            DWORD read = 0;
            if (WinHttpReadData(hReq, chunk.data(), avail, &read) && read > 0) {
                chunk.resize(read);
                outResponseBody += chunk;
            }
            if (outResponseBody.size() > 64 * 1024) break;
        }
        ok = (outStatusCode >= 200 && outStatusCode < 300);
    }

    WinHttpCloseHandle(hReq);
    WinHttpCloseHandle(hConnect);
    WinHttpCloseHandle(hSession);
    return ok;
}

// 进程级惰性复用 HWND_MESSAGE 剪贴板所有者窗口守护：
//   - 同线程首次调用或原所属线程已退出 (!IsWindow) 时，惰性创建并缓存 HWND_MESSAGE，
//     在进程生命周期内复用，使 OpenClipboard(hwnd) + EmptyClipboard() 始终持有有效 Clipboard Owner；
//   - 若跨线程调用或创建失败，优先回退当前线程活动窗口 (GetActiveWindow)，无活动窗口时创建本线程
//     轻量临时 HWND_MESSAGE（退出前先 CloseClipboard 再 DestroyWindow），极端失败再安全回退 nullptr。
struct ClipboardOwnerScope {
    HWND hwnd = nullptr;
    bool transient = false;

    ClipboardOwnerScope() {
        static std::mutex s_ownerMutex;
        static HWND s_cachedOwner = nullptr;
        static DWORD s_cachedOwnerTid = 0;

        const DWORD currentTid = GetCurrentThreadId();
        {
            std::lock_guard<std::mutex> lock(s_ownerMutex);
            if (s_cachedOwner != nullptr && IsWindow(s_cachedOwner)) {
                if (s_cachedOwnerTid == currentTid) {
                    hwnd = s_cachedOwner;
                    return;
                }
            } else {
                HWND created = CreateWindowExW(
                    0,
                    L"STATIC",
                    L"Tools3000FeedbackClipboardOwner",
                    0,
                    0, 0, 0, 0,
                    HWND_MESSAGE,
                    nullptr,
                    GetModuleHandleW(nullptr),
                    nullptr);
                if (created != nullptr) {
                    s_cachedOwner = created;
                    s_cachedOwnerTid = currentTid;
                    hwnd = s_cachedOwner;
                    return;
                }
                s_cachedOwner = nullptr;
                s_cachedOwnerTid = 0;
            }
        }

        if (HWND active = GetActiveWindow(); active != nullptr && IsWindow(active)) {
            hwnd = active;
            return;
        }
        if (HWND tempOwner = CreateWindowExW(
                0,
                L"STATIC",
                L"Tools3000FeedbackClipboardTempOwner",
                0,
                0, 0, 0, 0,
                HWND_MESSAGE,
                nullptr,
                GetModuleHandleW(nullptr),
                nullptr);
            tempOwner != nullptr) {
            hwnd = tempOwner;
            transient = true;
            return;
        }
        hwnd = nullptr;
    }

    ~ClipboardOwnerScope() {
        if (transient && hwnd != nullptr) {
            DestroyWindow(hwnd);
        }
    }

    ClipboardOwnerScope(const ClipboardOwnerScope&) = delete;
    ClipboardOwnerScope& operator=(const ClipboardOwnerScope&) = delete;
};

struct ScopedClipboardLock {
    tools3000::core::ScopedClipboardSession session;
    bool opened = false;
    DWORD lastError = 0;

    ScopedClipboardLock() = default;

    bool open(HWND owner, int maxAttempts = 6, DWORD retryDelayMs = 12) {
        opened = session.open(owner, maxAttempts, retryDelayMs);
        lastError = session.lastError();
        return opened;
    }

    void close() noexcept {
        session.close();
        opened = false;
    }

    ~ScopedClipboardLock() { close(); }

    ScopedClipboardLock(const ScopedClipboardLock&) = delete;
    ScopedClipboardLock& operator=(const ScopedClipboardLock&) = delete;
};

struct ScopedHGlobal {
    HGLOBAL handle = nullptr;

    explicit ScopedHGlobal(HGLOBAL h = nullptr) noexcept : handle(h) {}
    ~ScopedHGlobal() {
        if (handle != nullptr) {
            GlobalFree(handle);
        }
    }

    HGLOBAL release() noexcept {
        HGLOBAL h = handle;
        handle = nullptr;
        return h;
    }

    ScopedHGlobal(const ScopedHGlobal&) = delete;
    ScopedHGlobal& operator=(const ScopedHGlobal&) = delete;
};

}  // namespace

RedactionReport FeedbackDiagnosticService::redactSensitiveText(const std::string& input) {
    RedactionReport report;
    report.redactedText = input;
    if (input.empty()) return report;

    auto applyRule = [&](const std::regex& re, const std::string& replacement) {
        std::string out;
        out.reserve(report.redactedText.size());
        auto begin = std::sregex_iterator(report.redactedText.begin(), report.redactedText.end(), re);
        auto end = std::sregex_iterator();
        size_t lastPos = 0;
        for (auto it = begin; it != end; ++it) {
            const auto& m = *it;
            out.append(report.redactedText, lastPos, static_cast<size_t>(m.position()) - lastPos);
            out.append(m.format(replacement));
            lastPos = static_cast<size_t>(m.position() + m.length());
            ++report.totalReplacements;
        }
        if (lastPos > 0) {
            out.append(report.redactedText, lastPos, std::string::npos);
            report.redactedText = std::move(out);
        }
    };

    try {
        // 1. Windows 用户目录路径 (支持中英及非 ASCII 用户名)
        static const std::regex kWinUserPath(
            R"(([A-Za-z]:[/\\]Users[/\\])([^/\\\r\n\t"':*?<>|]+))", std::regex::icase);
        applyRule(kWinUserPath, "$1<USER>");

        // 2. URL 内嵌凭据 (https://user:pass@host)
        static const std::regex kUrlCreds(
            R"((https?://)([^/\s:@]+):([^/\s@]+)@)", std::regex::icase);
        applyRule(kUrlCreds, "$1[REDACTED_CRED]@");

        // 3. JWT & Bearer Token
        static const std::regex kBearerToken(
            R"((Bearer\s+)[A-Za-z0-9\-._~+/]+=*)", std::regex::icase);
        applyRule(kBearerToken, "$1[REDACTED_TOKEN]");
        static const std::regex kJwtToken(
            R"(\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b)");
        applyRule(kJwtToken, "[REDACTED_TOKEN]");

        // 4. 主流平台 API Key / Token (GitHub / OpenAI / Anthropic / AWS / Slack)
        static const std::regex kApiKeys(
            R"(\b(?:ghp_[A-Za-z0-9]{20,}|gho_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|sk-[A-Za-z0-9\-_]{20,}|AKIA[0-9A-Z]{16}|xox[baprs]-[A-Za-z0-9-]{16,})\b)");
        applyRule(kApiKeys, "[REDACTED_KEY]");

        // 5. 通用敏感键值对 (password / token / secret / api_key / authorization)
        static const std::regex kSecretKv(
            R"(((?:password|passwd|secret|api[_-]?key|access[_-]?token|refresh[_-]?token|authorization)\s*[:=]\s*["']?)([^"'\s,;}\r\n]{4,}))",
            std::regex::icase);
        applyRule(kSecretKv, "$1[REDACTED_SECRET]");

        // 6. 电子邮箱
        static const std::regex kEmail(
            R"(\b[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}\b)");
        applyRule(kEmail, "[REDACTED_EMAIL]");

        // 7. Windows 账户 SID (保留前缀，隐藏域/用户段)
        static const std::regex kWinSid(
            R"(\bS-1-5-21-\d+-\d+-\d+-\d+\b)");
        applyRule(kWinSid, "S-1-5-21-[REDACTED_SID]");

        // 8. 非回环 IPv4 地址 (放行 127.0.0.1 / 0.0.0.0 便于诊断本地绑定，并豁免 4 段式软件/模块版本号防误脱敏)
        static const std::regex kIpv4(
            R"(\b(?:(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\.){3}(?:25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)\b)");
        auto isFourPartVersionToken = [](const std::string& text, size_t matchPos, size_t matchLen) -> bool {
            // 1) 前缀显式版本标记：v1.7.20.0 / version=1.7.20.0 / ver: 1.7.20.0 / build 10.0.26300.1
            if (matchPos > 0) {
                const char prev = text[matchPos - 1];
                if ((prev == 'v' || prev == 'V') &&
                    (matchPos == 1 || !std::isalnum(static_cast<unsigned char>(text[matchPos - 2])))) {
                    return true;
                }
            }
            const size_t prefixStart = (matchPos > 64) ? (matchPos - 64) : 0;
            std::string prefix = text.substr(prefixStart, matchPos - prefixStart);
            std::transform(prefix.begin(), prefix.end(), prefix.begin(), [](unsigned char c) {
                return static_cast<char>(std::tolower(c));
            });
            // 2) 括号内紧跟可执行/DLL 模块名或 WER Process/FaultModule 上下文：Tools3000_Service.exe (1.7.4.0)
            if (matchPos > 0 && text[matchPos - 1] == '(' &&
                (matchPos + matchLen) < text.size() && text[matchPos + matchLen] == ')') {
                if (prefix.find(".exe") != std::string::npos ||
                    prefix.find(".dll") != std::string::npos ||
                    prefix.find(".sys") != std::string::npos ||
                    prefix.find("process=") != std::string::npos ||
                    prefix.find("faultmodule=") != std::string::npos ||
                    prefix.find("module=") != std::string::npos ||
                    prefix.find("version") != std::string::npos) {
                    return true;
                }
            }
            // 3) 行内显式 version/ver/fileversion/productversion/osversion/build 键值对上下文
            static const std::regex kVersionKeyPrefix(
                R"((?:file|product|app|module|os|driver|kernel)?\s*(?:version|ver|build)\s*[:=\s\(]+v?$)");
            return std::regex_search(prefix, kVersionKeyPrefix);
        };
        {
            std::string out;
            out.reserve(report.redactedText.size());
            auto begin = std::sregex_iterator(report.redactedText.begin(), report.redactedText.end(), kIpv4);
            auto end = std::sregex_iterator();
            size_t lastPos = 0;
            for (auto it = begin; it != end; ++it) {
                const auto& m = *it;
                const std::string ip = m.str();
                const size_t pos = static_cast<size_t>(m.position());
                const size_t len = static_cast<size_t>(m.length());
                if (ip == "127.0.0.1" || ip == "0.0.0.0" || isFourPartVersionToken(report.redactedText, pos, len)) {
                    continue;
                }
                out.append(report.redactedText, lastPos, pos - lastPos);
                out.append("[REDACTED_IP]");
                lastPos = pos + len;
                ++report.totalReplacements;
            }
            if (lastPos > 0) {
                out.append(report.redactedText, lastPos, std::string::npos);
                report.redactedText = std::move(out);
            }
        }

        // 9. 中国大陆 11 位手机号 (精准边界，避免误伤长数字串)
        static const std::regex kCnPhone(
            R"((^|[^0-9])(1[3-9]\d{9})($|[^0-9]))");
        applyRule(kCnPhone, "$1[REDACTED_PHONE]$3");

        // 10. 18 位中国大陆居民身份证号
        static const std::regex kCnIdCard(
            R"((^|[^0-9])([1-9]\d{5}(?:19|20)\d{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12]\d|3[01])\d{3}[0-9Xx])($|[^0-9]))");
        applyRule(kCnIdCard, "$1[REDACTED_ID]$3");
    } catch (...) {
        // 正则引擎极端异常下安全返回当前已脱敏结果
    }

    return report;
}

FeedbackBundlePreview FeedbackDiagnosticService::buildDiagnosticPreview(
    const FeedbackSubmissionInput& input,
    size_t maxLogLines) {
    FeedbackBundlePreview preview;
    preview.environment = collectSanitizedEnvironmentSnapshot();

    const std::string rawRelay = trimAscii(
        ConfigManager::instance().get<std::string>("/feedback/relayEndpoint", ""));
    const std::string rawRelayLower = WinUtils::toLower(rawRelay);
    if (rawRelayLower == "disabled" || rawRelayLower == "none") {
        preview.relayConfigured = false;
        preview.relayEndpoint.clear();
    } else if (rawRelay.empty()) {
        preview.relayEndpoint = kDefaultFeedbackRelayEndpoint;
        preview.relayConfigured = true;
    } else {
        preview.relayEndpoint = rawRelay;
        preview.relayConfigured = (rawRelay.rfind("https://", 0) == 0);
    }

    uint32_t redactions = 0;
    if (input.includeLogs) {
        const std::filesystem::path mainLogPath = WinUtils::getLogDirectory() / L"tools3000.log";
        const std::string rawMain = readTailLinesUtf8(mainLogPath, maxLogLines);
        if (!rawMain.empty()) {
            auto r = redactSensitiveText(rawMain);
            preview.redactedMainLog = std::move(r.redactedText);
            redactions += r.totalReplacements;
        }

        PWSTR programData = nullptr;
        if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_ProgramData, 0, nullptr, &programData)) && programData) {
            const std::filesystem::path svcLogPath =
                std::filesystem::path(programData) / L"Tools3000" / L"logs" / L"Tools3000_Service.log";
            CoTaskMemFree(programData);
            const std::string rawSvc = readTailLinesUtf8(svcLogPath, maxLogLines);
            if (!rawSvc.empty()) {
                auto r = redactSensitiveText(rawSvc);
                preview.redactedServiceLog = std::move(r.redactedText);
                redactions += r.totalReplacements;
            }
        }

        const std::filesystem::path wkLogPath = WinUtils::getLogDirectory() / L"window_kit.log";
        const std::string rawWk = readTailLinesUtf8(wkLogPath, maxLogLines);
        if (!rawWk.empty()) {
            auto r = redactSensitiveText(rawWk);
            preview.redactedWindowKitLog = std::move(r.redactedText);
            redactions += r.totalReplacements;
        }

        const std::string rawCrash = readLatestCrashSummaryUtf8();
        if (!rawCrash.empty()) {
            auto r = redactSensitiveText(rawCrash);
            preview.redactedLatestCrash = std::move(r.redactedText);
            redactions += r.totalReplacements;
        }

        // #448 回捞上一会话非正常退出临终日志面包屑（7 天内有效，上限 16 KB，完整走 10 维脱敏管线）
        const std::string rawUncleanTail = CrashSessionTracker::readRecentUncleanSessionTailUtf8(
            WinUtils::getAppDataDirectory() / L"crashes",
            CrashSessionTracker::kDefaultFeedbackTailMaxBytes);
        if (!rawUncleanTail.empty()) {
            auto r = redactSensitiveText(rawUncleanTail);
            preview.redactedLastUncleanTail = std::move(r.redactedText);
            redactions += r.totalReplacements;
        }

        // #448 纯只读回捞最近 24 小时本机 Windows Application Event Log 中的 Tools3000 崩溃摘要 (WER 1000/1001)
        const auto werEvents = WerEventLogCollector::queryRecentTools3000Events();
        const std::string rawWer = WerEventLogCollector::formatCrashSummaries(werEvents);
        if (!rawWer.empty()) {
            auto r = redactSensitiveText(rawWer);
            preview.redactedWerCrashEvents = std::move(r.redactedText);
            redactions += r.totalReplacements;
            if (!preview.redactedLatestCrash.empty()) {
                preview.redactedLatestCrash += "\n\n" + preview.redactedWerCrashEvents;
            } else {
                preview.redactedLatestCrash = preview.redactedWerCrashEvents;
            }
        }
    }

    auto descRed = redactSensitiveText(input.description);
    auto stepsRed = redactSensitiveText(input.stepsToReproduce);
    redactions += descRed.totalReplacements + stepsRed.totalReplacements;
    preview.totalRedactions = redactions;

    const std::string typeTag =
        (input.feedbackType == "feature") ? "Feature Request" :
        (input.feedbackType == "performance") ? "Performance / Memory" :
        (input.feedbackType == "other") ? "General Feedback" : "Bug Report";

    std::vector<std::string> allCompactLines;
    std::vector<std::string> alertLines;
    if (input.includeLogs && !preview.redactedMainLog.empty()) {
        splitLinesAndExtractAlerts(preview.redactedMainLog, allCompactLines, alertLines);
    }

    std::ostringstream md;
    md << "## [" << typeTag << "] " << (input.title.empty() ? "User Feedback" : input.title) << "\n\n";
    md << "### Description\n" << (descRed.redactedText.empty() ? "(No description provided)" : descRed.redactedText) << "\n\n";
    if (!stepsRed.redactedText.empty()) {
        md << "### Steps to Reproduce\n" << stepsRed.redactedText << "\n\n";
    }
    const auto decodedAttachments = collectDecodedScreenshots(input);
    preview.bundleRequired = input.includeLogs || !decodedAttachments.empty();
    if (!decodedAttachments.empty()) {
        json attArr = json::array();
        for (const auto& att : decodedAttachments) {
            const auto nameRed = redactSensitiveText(att.displayName);
            redactions += nameRed.totalReplacements;
            attArr.push_back({
                {"zipName", att.zipEntryName},
                {"name", nameRed.redactedText},
                {"kind", att.kind},
                {"mimeType", att.mimeType},
                {"byteSize", att.rawBytes.size()}
            });
        }
        preview.environment["attachments"] = std::move(attArr);
        preview.totalRedactions = redactions;
    }

    md << "### Environment Snapshot\n```json\n" << preview.environment.dump(2, ' ', false, json::error_handler_t::replace) << "\n```\n\n";
    if (!decodedAttachments.empty()) {
        std::vector<const DecodedScreenshotAttachment*> imageAtts;
        std::vector<const DecodedScreenshotAttachment*> clipAtts;
        for (const auto& att : decodedAttachments) {
            if (att.kind == "clip") clipAtts.push_back(&att);
            else imageAtts.push_back(&att);
        }
        if (!imageAtts.empty()) {
            md << "### Attached Screenshots (" << imageAtts.size() << ")\n";
            for (const auto* att : imageAtts) {
                const auto nameRed = redactSensitiveText(att->displayName);
                md << "- `" << att->zipEntryName << "` (" << nameRed.redactedText
                   << ", " << formatHumanByteSize(att->rawBytes.size()) << ")\n";
            }
            md << "\n";
        }
        if (!clipAtts.empty()) {
            md << "### Attached Screen Recording\n";
            for (const auto* att : clipAtts) {
                const auto nameRed = redactSensitiveText(att->displayName);
                md << "- `" << att->zipEntryName << "` (" << nameRed.redactedText
                   << ", " << formatHumanByteSize(att->rawBytes.size()) << ")\n";
            }
            md << "\n";
        }
    }
    if (!alertLines.empty()) {
        md << "### Warnings & Errors\n```text\n";
        const size_t startAlert = alertLines.size() > 15 ? alertLines.size() - 15 : 0;
        for (size_t i = startAlert; i < alertLines.size(); ++i) {
            md << alertLines[i] << '\n';
        }
        md << "```\n\n";
    }
    if (input.includeLogs && !preview.redactedMainLog.empty()) {
        const size_t tailKeep = 4800;
        const std::string excerpt = WinUtils::truncateUtf8Tail(
            preview.redactedMainLog, tailKeep, /*alignToLineStart=*/true);
        md << "### Redacted Log Excerpt\n```text\n" << excerpt << "\n```\n";
    }
    if (input.includeLogs && !preview.redactedLatestCrash.empty()) {
        const std::string crashExcerpt = WinUtils::truncateUtf8Head(preview.redactedLatestCrash, 2400);
        md << "\n### Latest Crash / Terminate Summary\n```text\n" << crashExcerpt << "\n```\n";
    }
    if (input.includeLogs && !preview.redactedLastUncleanTail.empty()) {
        const std::string uncleanExcerpt = buildCompactTailExcerptKeepingHeader(
            preview.redactedLastUncleanTail, 3200);
        md << "\n### Previous Unclean Session Tail\n```text\n" << uncleanExcerpt << "\n```\n";
    }
    preview.markdownReport = WinUtils::sanitizeUtf8(md.str());

    // 预填 GitHub Issue URL（严格保尾部最新日志、独立提纯报错、闭合 Markdown 块，并附 8 语种 Ctrl+V 粘贴引导）
    const std::string issueTitle = WinUtils::sanitizeUtf8(
        "[" + typeTag + "] " + (input.title.empty() ? "Feedback" : input.title));
    std::vector<std::string> issueLabels;
    issueLabels.push_back(
        (input.feedbackType == "feature") ? "enhancement" :
        (input.feedbackType == "performance") ? "performance" : "bug");
    if (preview.environment.value("isPreRelease", false)) {
        if (std::find(issueLabels.begin(), issueLabels.end(), "beta") == issueLabels.end()) {
            issueLabels.push_back("beta");
        }
    }
    std::string labelParam;
    for (size_t i = 0; i < issueLabels.size(); ++i) {
        if (i > 0) labelParam.push_back(',');
        labelParam += issueLabels[i];
    }
    const std::string urlPrefix = std::string(kGitHubIssuesNewUrl) +
        "?labels=" + urlEncodeComponent(labelParam) +
        "&title=" + urlEncodeComponent(WinUtils::truncateUtf8Head(issueTitle, 180)) +
        "&body=";

    const std::string effectiveLocale = preview.environment.value("effectiveLocale", std::string("en"));
    const std::string pasteGuide = buildLocalizedPasteGuideMarkdown(effectiveLocale);

    const std::string safeDesc = descRed.redactedText.empty()
        ? "(No description provided)"
        : WinUtils::truncateUtf8Head(descRed.redactedText, 1500);
    const std::string safeSteps = stepsRed.redactedText.empty()
        ? ""
        : WinUtils::truncateUtf8Head(stepsRed.redactedText, 600);

    std::ostringstream urlHead;
    urlHead << "### Description\n" << safeDesc << "\n\n";
    if (!safeSteps.empty()) {
        urlHead << "### Steps to Reproduce\n" << safeSteps << "\n\n";
    }
    urlHead << "### Environment Snapshot\n```json\n"
            << preview.environment.dump(-1, ' ', false, json::error_handler_t::replace)
            << "\n```\n\n";

    if (input.includeLogs && !preview.redactedLatestCrash.empty()) {
        urlHead << "### Latest Crash Summary\n```text\n"
                << WinUtils::truncateUtf8Head(preview.redactedLatestCrash, 900)
                << "\n```\n\n";
    }
    if (input.includeLogs && !preview.redactedLastUncleanTail.empty()) {
        urlHead << "### Previous Unclean Session Tail\n```text\n"
                << buildCompactTailExcerptKeepingHeader(preview.redactedLastUncleanTail, 800)
                << "\n```\n\n";
    }

    if (!alertLines.empty()) {
        urlHead << "### Warnings & Errors\n```text\n";
        const size_t startIdx = alertLines.size() > 10 ? alertLines.size() - 10 : 0;
        for (size_t i = startIdx; i < alertLines.size(); ++i) {
            urlHead << WinUtils::truncateUtf8Head(alertLines[i], 220) << '\n';
        }
        urlHead << "```\n\n";
    }

    const std::string requestedChannel = normalizeSubmitChannel(input.submitChannel);
    const bool includePasteGuideInUrl = preview.bundleRequired || (requestedChannel == "relay");
    const std::string fixedHead = WinUtils::sanitizeUtf8(urlHead.str());
    const std::string fixedFoot = includePasteGuideInUrl ? ("\n" + pasteGuide + "\n\n") : "";

    constexpr size_t kMaxTotalUrlChars = 7000;
    const size_t baseEncodedLen =
        urlPrefix.size() + urlEncodeComponent(fixedHead).size() + urlEncodeComponent(fixedFoot).size();

    std::string traceSection;
    if (!allCompactLines.empty() && baseEncodedLen + 220 < kMaxTotalUrlChars) {
        const std::string traceOpen = "<details open>\n<summary>Recent Runtime Trace (Latest First-hand Context)</summary>\n\n```text\n";
        const std::string traceClose = "```\n</details>\n";
        size_t usedBudget = baseEncodedLen + urlEncodeComponent(traceOpen).size() + urlEncodeComponent(traceClose).size();

        std::deque<std::string> chosenTail;
        const size_t maxLinesToScan = (std::min)(allCompactLines.size(), static_cast<size_t>(45));
        for (size_t k = 0; k < maxLinesToScan; ++k) {
            const std::string& rawLine = allCompactLines[allCompactLines.size() - 1 - k];
            const std::string clippedLine = WinUtils::truncateUtf8Head(rawLine, 220) + "\n";
            const size_t encodedLineCost = urlEncodeComponent(clippedLine).size();
            if (usedBudget + encodedLineCost > kMaxTotalUrlChars) {
                break;
            }
            chosenTail.push_front(clippedLine);
            usedBudget += encodedLineCost;
        }

        if (!chosenTail.empty()) {
            std::ostringstream ts;
            ts << traceOpen;
            for (const auto& ln : chosenTail) {
                ts << ln;
            }
            ts << traceClose;
            traceSection = WinUtils::sanitizeUtf8(ts.str());
        }
    }

    std::string bodyForUrl = fixedHead + traceSection + fixedFoot;
    if (urlPrefix.size() + urlEncodeComponent(bodyForUrl).size() > 7600) {
        bodyForUrl = WinUtils::truncateUtf8Head(fixedHead, 1800) + fixedFoot;
    }
    preview.githubIssueUrl = urlPrefix + urlEncodeComponent(bodyForUrl);

    return preview;
}

bool FeedbackDiagnosticService::exportDiagnosticZipBundle(
    const FeedbackSubmissionInput& input,
    const std::filesystem::path& outputZipPath,
    std::string& outError,
    uint32_t* outTotalRedactions) {
    outError.clear();
    const auto preview = buildDiagnosticPreview(input, kDefaultLogLines);
    if (outTotalRedactions) *outTotalRedactions = preview.totalRedactions;

    std::vector<std::pair<std::string, std::string>> entries;
    entries.emplace_back("report.md", preview.markdownReport);
    entries.emplace_back("environment.json", preview.environment.dump(2, ' ', false, json::error_handler_t::replace));
    if (input.includeLogs && !preview.redactedMainLog.empty()) {
        entries.emplace_back("tools3000_redacted.log", preview.redactedMainLog);
    }
    if (input.includeLogs && !preview.redactedServiceLog.empty()) {
        entries.emplace_back("service_redacted.log", preview.redactedServiceLog);
    }
    if (input.includeLogs && !preview.redactedWindowKitLog.empty()) {
        entries.emplace_back("window_kit_redacted.log", preview.redactedWindowKitLog);
    }
    if (input.includeLogs && !preview.redactedLatestCrash.empty()) {
        entries.emplace_back("latest_crash_redacted.txt", preview.redactedLatestCrash);
    }
    if (input.includeLogs && !preview.redactedLastUncleanTail.empty()) {
        entries.emplace_back("last_unclean_session_tail.log", preview.redactedLastUncleanTail);
    }

    // 附带全部已校验截图（多图模式按 screenshot_1..N 打包，单图旧字段保持 screenshot.<ext> 向下兼容）
    const auto decodedAttachments = collectDecodedScreenshots(input);
    for (const auto& att : decodedAttachments) {
        entries.emplace_back(att.zipEntryName, att.rawBytes);
    }

    if (!writeSimpleStoreZip(outputZipPath, entries)) {
        outError = "write_zip_failed";
        return false;
    }
    return true;
}

std::string FeedbackDiagnosticService::computeLightweightPowNonce(
    const std::string& challengePrefix,
    uint32_t leadingZeroHexDigits) {
    const uint32_t targetZeros = std::clamp(leadingZeroHexDigits, 1u, 6u);
    const std::string zeroPrefix(targetZeros, '0');
    for (uint64_t nonce = 0; nonce < 5'000'000ull; ++nonce) {
        const std::string candidate = std::to_string(nonce);
        const std::string digest = sha256Hex(challengePrefix + ":" + candidate);
        if (digest.size() >= targetZeros && digest.compare(0, targetZeros, zeroPrefix) == 0) {
            return candidate;
        }
    }
    return "0";
}

FeedbackSubmitOutcome FeedbackDiagnosticService::submitFeedback(const FeedbackSubmissionInput& input) {
    FeedbackSubmitOutcome outcome;
    const std::string channel = normalizeSubmitChannel(input.submitChannel);
    outcome.requestedChannel = channel;

    const auto preview = buildDiagnosticPreview(input, kDefaultLogLines);
    outcome.totalRedactions = preview.totalRedactions;
    outcome.markdownReport = preview.markdownReport;
    outcome.issueUrl = preview.githubIssueUrl;

    const auto decodedAttachments = collectDecodedScreenshots(input);
    const bool needsLocalBundle = input.includeLogs || !decodedAttachments.empty();

    // 轨 1（显式选择 "relay" 免登录一键直提）：仅当用户选择 relay 时才触发网络直传
    if (channel == "relay") {
        if (!preview.relayConfigured) {
            outcome.relayFallbackReason = "relay_not_configured";
            outcome.errorMessage = "relay_not_configured";
        } else {
            const auto nowSec = static_cast<uint64_t>(std::time(nullptr));
            const std::string challenge = "t3k-" + std::to_string(nowSec);
            const std::string nonce = computeLightweightPowNonce(challenge, 4);

            json relayShots = json::array();
            size_t relayShotChars = 0;
            constexpr size_t kMaxRelayScreenshotsChars = 11u * 1024u * 1024u + 512u * 1024u;
            for (const auto& att : decodedAttachments) {
                if (!att.dataUri.empty() && relayShotChars + att.dataUri.size() <= kMaxRelayScreenshotsChars) {
                    relayShotChars += att.dataUri.size();
                    json item = {
                        {"name", att.zipEntryName},
                        {"originalName", redactSensitiveText(att.displayName).redactedText},
                        {"kind", att.kind},
                        {"size", att.rawBytes.size()},
                        {"dataUri", att.dataUri}
                    };
                    if (att.durationSec > 0.0) {
                        item["durationSec"] = att.durationSec;
                    }
                    relayShots.push_back(std::move(item));
                }
            }
            const std::string legacySingleUri =
                (relayShots.empty() && !input.screenshotDataUri.empty() &&
                 input.screenshotDataUri.size() <= 4u * 1024u * 1024u)
                    ? input.screenshotDataUri
                    : std::string{};

            const json payload = {
                {"type", normalizeFeedbackType(input.feedbackType)},
                {"title", input.title},
                {"description", redactSensitiveText(input.description).redactedText},
                {"stepsToReproduce", redactSensitiveText(input.stepsToReproduce).redactedText},
                {"contact", input.contact},
                {"environment", preview.environment},
                {"redactedMainLog", input.includeLogs ? preview.redactedMainLog : ""},
                {"redactedServiceLog", input.includeLogs ? preview.redactedServiceLog : ""},
                {"redactedWindowKitLog", input.includeLogs ? preview.redactedWindowKitLog : ""},
                {"redactedLatestCrash", input.includeLogs ? preview.redactedLatestCrash : ""},
                {"redactedLastUncleanTail", input.includeLogs ? preview.redactedLastUncleanTail : ""},
                {"screenshotDataUri", legacySingleUri},
                {"screenshots", std::move(relayShots)}
            };

            std::string respBody;
            DWORD statusCode = 0;
            if (postJsonToRelayEndpoint(preview.relayEndpoint, nonce, challenge,
                                        payload.dump(-1, ' ', false, json::error_handler_t::replace),
                                        respBody, statusCode)) {
                const json parsed = json::parse(respBody, nullptr, false);
                outcome.ok = true;
                outcome.mode = "relay_submitted";
                outcome.bundleRequired = false;
                outcome.copiedToClipboard = false;
                if (parsed.is_object()) {
                    outcome.trackingId = parsed.value("trackingId", parsed.value("id", ""));
                    if (parsed.contains("issueNumber") && parsed["issueNumber"].is_number_integer()) {
                        outcome.issueNumber = parsed["issueNumber"].get<int>();
                    }
                    if (parsed.contains("issueUrl") && parsed["issueUrl"].is_string()) {
                        outcome.issueUrl = parsed["issueUrl"].get<std::string>();
                    }
                }
                outcome.issueNumber = FeedbackHistoryStore::extractIssueNumber(
                    outcome.issueNumber, outcome.trackingId, outcome.issueUrl);
                if (outcome.issueNumber > 0) {
                    if (outcome.trackingId.empty()) {
                        outcome.trackingId = "#" + std::to_string(outcome.issueNumber);
                    }
                    std::string displayTitle = trimAscii(input.title);
                    if (displayTitle.empty()) {
                        const std::string descTrim = trimAscii(input.description);
                        const size_t eol = descTrim.find_first_of("\r\n");
                        displayTitle = WinUtils::truncateUtf8Head(
                            eol == std::string::npos ? descTrim : descTrim.substr(0, eol), 100u);
                    }
                    (void)FeedbackHistoryStore::recordSubmitted(
                        outcome.issueNumber,
                        outcome.trackingId,
                        outcome.issueUrl,
                        displayTitle,
                        normalizeFeedbackType(input.feedbackType));
                }
                return outcome;
            }
            const std::string fallbackReason = resolveRelayFallbackReason(respBody, statusCode);
            outcome.relayFallbackReason = fallbackReason;
            outcome.errorMessage = fallbackReason;
        }
    } else if (!needsLocalBundle) {
        // 轨 2A（默认 "github" 通道且既未勾选日志也未附任何截图）：跳过落盘 .zip 与剪贴板，1 步直达预填 GitHub Issue
        outcome.ok = true;
        outcome.mode = "github_direct";
        outcome.bundleRequired = false;
        outcome.copiedToClipboard = false;
        return outcome;
    }

    // 轨 2B：默认 GitHub 附带日志/截图两步流，或 relay 失败自动无缝降级到本地脱敏 .zip + 剪贴板（绝不丢数据）
    outcome.bundleRequired = true;
    PWSTR downloads = nullptr;
    std::filesystem::path outDir;
    if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_Downloads, 0, nullptr, &downloads)) && downloads) {
        outDir = std::filesystem::path(downloads);
        CoTaskMemFree(downloads);
    } else {
        outDir = WinUtils::getAppDataDirectory() / L"feedback";
    }

    const time_t nowT = std::time(nullptr);
    tm localTm{};
    localtime_s(&localTm, &nowT);
    wchar_t stamp[64]{};
    std::swprintf(stamp, std::size(stamp), L"%04d%02d%02d_%02d%02d%02d",
                  localTm.tm_year + 1900, localTm.tm_mon + 1, localTm.tm_mday,
                  localTm.tm_hour, localTm.tm_min, localTm.tm_sec);

    const std::filesystem::path zipPath = outDir / (L"Tools3000_Feedback_" + std::wstring(stamp) + L".zip");
    std::string zipErr;
    if (exportDiagnosticZipBundle(input, zipPath, zipErr)) {
        outcome.ok = true;
        outcome.mode = "fallback_local";
        outcome.exportedBundlePath = WinUtils::pathToUtf8(zipPath);

        // 若用户附带了截图，全部截图均已内置于 .zip 内部，同时落地独立副本供前端按需使用；
        // 默认剪贴板仅放置单个 .zip（严禁同时把图片与 .zip 塞入同一 CF_HDROP），
        // 彻底杜绝 GitHub Issue 编辑器单次 Ctrl+V 输出 <img ... />\n[...zip](...) 缺空行导致 .zip 链接失效并被后台回收为 404！
        if (!decodedAttachments.empty()) {
            const std::filesystem::path tempDir = WinUtils::getAppDataDirectory() / L"feedback";
            std::error_code dirEc;
            std::filesystem::create_directories(tempDir, dirEc);
            for (size_t idx = 0; idx < decodedAttachments.size(); ++idx) {
                const auto& att = decodedAttachments[idx];
                const std::wstring extW = WinUtils::utf8ToWstring(att.ext);
                const std::wstring suffixW = (decodedAttachments.size() == 1u)
                    ? extW
                    : (L"_" + std::to_wstring(idx + 1u) + extW);
                const std::filesystem::path candidateImg =
                    tempDir / (L"Tools3000_Screenshot_" + std::wstring(stamp) + suffixW);
                if (WinUtils::atomicWriteFileWithFlush(candidateImg.wstring(), att.rawBytes)) {
                    const std::string utf8Img = WinUtils::pathToUtf8(candidateImg);
                    if (outcome.exportedScreenshotPath.empty()) {
                        outcome.exportedScreenshotPath = utf8Img;
                    }
                    outcome.exportedScreenshotPaths.push_back(utf8Img);
                }
            }
        }

        outcome.copiedToClipboard = copyDiagnosticFilesToClipboard(zipPath, {});
    } else {
        outcome.ok = false;
        outcome.mode = "fallback_local";
        outcome.errorMessage = zipErr;
    }
    return outcome;
}

bool FeedbackDiagnosticService::copyDiagnosticFilesToClipboard(
    const std::filesystem::path& bundleZipPath,
    const std::filesystem::path& optionalScreenshotPath) {
    auto logFailure = [](const char* stage, DWORD err) {
        LOG_WARN("FeedbackDiagnosticService: clipboard copy failed at stage={} err={}", stage, err);
    };

    std::vector<std::wstring> files;
    std::error_code ec;
    if (!optionalScreenshotPath.empty() && std::filesystem::is_regular_file(optionalScreenshotPath, ec) && !ec) {
        std::filesystem::path normalized = optionalScreenshotPath;
        normalized.make_preferred();
        files.push_back(normalized.wstring());
    }
    ec.clear();
    if (!bundleZipPath.empty() && std::filesystem::is_regular_file(bundleZipPath, ec) && !ec) {
        std::filesystem::path normalized = bundleZipPath;
        normalized.make_preferred();
        files.push_back(normalized.wstring());
    }
    if (files.empty()) {
        logFailure("no_valid_files", ERROR_FILE_NOT_FOUND);
        return false;
    }

    size_t totalChars = 1u;
    for (const auto& f : files) {
        totalChars += f.size() + 1u;
    }
    const size_t dropBytes = sizeof(DROPFILES) + totalChars * sizeof(wchar_t);
    ScopedHGlobal hDrop(GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, dropBytes));
    if (!hDrop.handle) {
        logFailure("alloc_hdrop", GetLastError());
        return false;
    }
    auto* df = static_cast<DROPFILES*>(GlobalLock(hDrop.handle));
    if (!df) {
        logFailure("lock_hdrop", GetLastError());
        return false;
    }
    df->pFiles = sizeof(DROPFILES);
    df->fWide = TRUE;
    wchar_t* cursor = reinterpret_cast<wchar_t*>(reinterpret_cast<uint8_t*>(df) + sizeof(DROPFILES));
    for (const auto& f : files) {
        std::memcpy(cursor, f.c_str(), (f.size() + 1u) * sizeof(wchar_t));
        cursor += f.size() + 1u;
    }
    *cursor = L'\0';
    GlobalUnlock(hDrop.handle);

    // 严格 RAII 生命周期顺序：退出时先释放剪贴板锁 (CloseClipboard)，再按需销毁临时所有者窗口
    ClipboardOwnerScope ownerScope;
    ScopedClipboardLock clipLock;
    if (!clipLock.open(ownerScope.hwnd)) {
        logFailure("open_clipboard", clipLock.lastError);
        return false;
    }

    if (EmptyClipboard() == FALSE) {
        logFailure("empty_clipboard", GetLastError());
        return false;
    }

    if (!SetClipboardData(CF_HDROP, hDrop.handle)) {
        logFailure("set_hdrop", GetLastError());
        return false;
    }
    (void)hDrop.release();  // 系统已接管 CF_HDROP 句柄所有权

    auto setClipboardDword = [&](const wchar_t* fmtName, DWORD val, const char* stage) -> bool {
        const UINT fmt = RegisterClipboardFormatW(fmtName);
        if (fmt == 0) {
            logFailure(stage, GetLastError());
            return false;
        }
        ScopedHGlobal hMem(GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, sizeof(DWORD)));
        if (!hMem.handle) {
            logFailure(stage, GetLastError());
            return false;
        }
        void* p = GlobalLock(hMem.handle);
        if (!p) {
            logFailure(stage, GetLastError());
            return false;
        }
        std::memcpy(p, &val, sizeof(DWORD));
        GlobalUnlock(hMem.handle);
        if (!SetClipboardData(fmt, hMem.handle)) {
            logFailure(stage, GetLastError());
            return false;
        }
        (void)hMem.release();  // 系统已接管该自定义格式句柄所有权
        return true;
    };

    // 对齐 Windows 资源管理器原生复制文件协议，写入 Preferred DropEffect = DROPEFFECT_COPY (1)
    if (!setClipboardDword(CFSTR_PREFERREDDROPEFFECT, static_cast<DWORD>(DROPEFFECT_COPY), "set_preferred_drop_effect")) {
        return false;
    }

    // 挂载系统剪贴板隐私排除标记，避免诊断包自身污染用户的 Tools3000 剪贴板历史
    (void)setClipboardDword(L"ExcludeClipboardContentFromMonitorProcessing", 1u, "set_exclude_monitor_flag");
    (void)setClipboardDword(L"CanIncludeInClipboardHistory", 0u, "set_exclude_history_flag");
    (void)setClipboardDword(L"Clipboard Viewer Ignore", 0u, "set_viewer_ignore_flag");

    clipLock.close();
    LOG_INFO("FeedbackDiagnosticService: copied {} diagnostic file(s) to clipboard (CF_HDROP + PreferredDropEffect=COPY)",
             files.size());
    return true;
}

std::string FeedbackDiagnosticService::getGitHubNewIssueBaseUrl() {
    return kGitHubIssuesNewUrl;
}

std::vector<FeedbackScreenshotAttachment> FeedbackDiagnosticService::loadImageFilesAsAttachments(
    const std::vector<std::filesystem::path>& filePaths,
    size_t maxCount,
    size_t maxPerFileBytes,
    size_t* outSkippedOversized,
    size_t* outSkippedUnsupported) {
    if (outSkippedOversized) *outSkippedOversized = 0;
    if (outSkippedUnsupported) *outSkippedUnsupported = 0;

    const size_t effectiveMaxCount = (maxCount > 0)
        ? (std::min)(maxCount, kMaxMediaAttachments)
        : kMaxMediaAttachments;
    const size_t effectiveMaxPerFile = (maxPerFileBytes > 0)
        ? maxPerFileBytes
        : kMaxScreenshotAttachmentBytes;

    std::vector<FeedbackScreenshotAttachment> results;
    results.reserve((std::min)(filePaths.size(), effectiveMaxCount));
    size_t totalDecodedBytes = 0;
    size_t imageCount = 0;
    size_t clipCount = 0;

    for (const auto& imgPath : filePaths) {
        if (results.size() >= effectiveMaxCount) break;
        if (imgPath.empty()) continue;

        const std::string ext = WinUtils::toLower(WinUtils::wstringToUtf8(imgPath.extension().wstring()));
        const std::string mime = resolveFeedbackMediaMimeByExt(ext);
        if (mime.empty()) {
            if (outSkippedUnsupported) ++(*outSkippedUnsupported);
            continue;
        }
        const bool isClip = isFeedbackClipMime(mime);
        if ((isClip && clipCount >= kMaxClipAttachments) ||
            (!isClip && imageCount >= kMaxScreenshotAttachments)) {
            continue;
        }

        WIN32_FILE_ATTRIBUTE_DATA fad{};
        if (!GetFileAttributesExW(imgPath.c_str(), GetFileExInfoStandard, &fad) ||
            (fad.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) != 0 ||
            (fad.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) != 0) {
            if (outSkippedUnsupported) ++(*outSkippedUnsupported);
            continue;
        }

        ULARGE_INTEGER sz{};
        sz.LowPart = fad.nFileSizeLow;
        sz.HighPart = fad.nFileSizeHigh;
        if (sz.QuadPart == 0) {
            if (outSkippedUnsupported) ++(*outSkippedUnsupported);
            continue;
        }
        if (sz.QuadPart > effectiveMaxPerFile ||
            totalDecodedBytes + static_cast<size_t>(sz.QuadPart) > kMaxTotalMediaBytes) {
            if (outSkippedOversized) ++(*outSkippedOversized);
            continue;
        }

        std::ifstream ifs(imgPath, std::ios::binary);
        if (!ifs) {
            if (outSkippedUnsupported) ++(*outSkippedUnsupported);
            continue;
        }
        std::vector<uint8_t> bytes(static_cast<size_t>(sz.QuadPart));
        ifs.read(reinterpret_cast<char*>(bytes.data()), static_cast<std::streamsize>(bytes.size()));
        const size_t got = static_cast<size_t>(ifs.gcount());
        if (got == 0) {
            if (outSkippedUnsupported) ++(*outSkippedUnsupported);
            continue;
        }
        bytes.resize(got);
        // 短录屏（GIF / MP4 / WebM）在此强制校验文件魔数，防止伪装后缀；静态图片保持按扩展名兼容加载（打包与网关端二次校验魔数）
        if (isClip && !matchesFeedbackMediaMagic(mime, bytes.data(), bytes.size())) {
            if (outSkippedUnsupported) ++(*outSkippedUnsupported);
            continue;
        }
        const bool isEffectiveClip = isClip || (mime == "image/webp" && isAnimatedWebpPayload(bytes.data(), bytes.size()));
        if (isEffectiveClip && clipCount >= kMaxClipAttachments) {
            continue;
        }
        const std::string b64 = encodeBase64Payload(bytes.data(), bytes.size());
        if (b64.empty()) continue;

        totalDecodedBytes += bytes.size();
        if (isEffectiveClip) ++clipCount;
        else ++imageCount;
        FeedbackScreenshotAttachment att{};
        att.name = sanitizeAttachmentDisplayName(
            WinUtils::wstringToUtf8(imgPath.filename().wstring()),
            (isEffectiveClip ? "clip_" : "screenshot_") + std::to_string(isEffectiveClip ? clipCount : imageCount) + ext);
        att.dataUri = "data:" + mime + ";base64," + b64;
        att.byteSize = bytes.size();
        att.kind = isEffectiveClip ? "clip" : "image";
        results.push_back(std::move(att));
    }
    return results;
}

ClipboardImageAttachment FeedbackDiagnosticService::readClipboardImageAsDataUri(size_t maxImageBytes) {
    ClipboardImageAttachment result;
    const size_t effectiveLimit = (maxImageBytes > 0) ? maxImageBytes : kMaxScreenshotAttachmentBytes;

    tools3000::core::ScopedClipboardSession clipGuard;
    if (!clipGuard.open(nullptr, 5, 15)) {
        return result;
    }

    // 路径 1：剪贴板包含在资源管理器中复制的图片文件 (CF_HDROP)
    if (IsClipboardFormatAvailable(CF_HDROP)) {
        if (HANDLE hDrop = GetClipboardData(CF_HDROP)) {
            HDROP drop = static_cast<HDROP>(hDrop);
            const UINT count = DragQueryFileW(drop, 0xFFFFFFFFu, nullptr, 0);
            if (count > 0) {
                const UINT len = DragQueryFileW(drop, 0, nullptr, 0);
                if (len > 0 && len < 4096) {
                    std::wstring filePathW(len, L'\0');
                    if (DragQueryFileW(drop, 0, filePathW.data(), len + 1) > 0) {
                        const std::filesystem::path imgPath(filePathW);
                        const std::string ext = WinUtils::toLower(WinUtils::wstringToUtf8(imgPath.extension().wstring()));
                        const std::string mime = resolveFeedbackMediaMimeByExt(ext);

                        if (!mime.empty()) {
                            clipGuard.close();
                            std::error_code ec;
                            if (std::filesystem::is_regular_file(imgPath, ec) && !ec) {
                                const auto fsz = std::filesystem::file_size(imgPath, ec);
                                if (!ec && fsz > 0) {
                                    const bool isClip = isFeedbackClipMime(mime);
                                    if (fsz > effectiveLimit) {
                                        result.tooLarge = true;
                                        result.byteSize = static_cast<size_t>(fsz);
                                        result.fileName = WinUtils::wstringToUtf8(imgPath.filename().wstring());
                                        result.kind = isClip ? "clip" : "image";
                                        result.mimeType = mime;
                                        return result;
                                    }
                                    std::ifstream ifs(imgPath, std::ios::binary);
                                    if (ifs) {
                                        std::vector<uint8_t> bytes(static_cast<size_t>(fsz));
                                        ifs.read(reinterpret_cast<char*>(bytes.data()), static_cast<std::streamsize>(bytes.size()));
                                        const size_t got = static_cast<size_t>(ifs.gcount());
                                        if (got > 0) {
                                            bytes.resize(got);
                                            if (matchesFeedbackMediaMagic(mime, bytes.data(), bytes.size())) {
                                                const bool isEffectiveClip = isClip || (mime == "image/webp" && isAnimatedWebpPayload(bytes.data(), bytes.size()));
                                                const std::string b64 = encodeBase64Payload(bytes.data(), bytes.size());
                                                if (!b64.empty()) {
                                                    result.ok = true;
                                                    result.dataUri = "data:" + mime + ";base64," + b64;
                                                    result.fileName = WinUtils::wstringToUtf8(imgPath.filename().wstring());
                                                    result.byteSize = bytes.size();
                                                    result.kind = isEffectiveClip ? "clip" : "image";
                                                    result.mimeType = mime;
                                                    return result;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            return result;
                        }
                    }
                }
            }
        }
    }

    // 路径 2：剪贴板包含截图位图 (CF_BITMAP / CF_DIB / CF_DIBV5) -> WIC 内存编码为 PNG Data URI
    if (!IsClipboardFormatAvailable(CF_BITMAP)) {
        return result;
    }
    HBITMAP hBmp = reinterpret_cast<HBITMAP>(GetClipboardData(CF_BITMAP));
    if (!hBmp) {
        return result;
    }

    const HRESULT comHr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    const bool needCoUninit = SUCCEEDED(comHr);
    struct ComUninitGuard {
        bool active = false;
        ~ComUninitGuard() {
            if (active) CoUninitialize();
        }
    } comGuard{needCoUninit};
    if (FAILED(comHr) && comHr != RPC_E_CHANGED_MODE) {
        return result;
    }

    Microsoft::WRL::ComPtr<IWICImagingFactory> wicFactory;
    if (FAILED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&wicFactory))) ||
        !wicFactory) {
        return result;
    }

    Microsoft::WRL::ComPtr<IWICBitmap> wicBitmap;
    // 在持有剪贴板期间将 HBITMAP 拷贝入独立 WIC 位图，随后立即释放系统剪贴板锁
    const HRESULT bmpHr = wicFactory->CreateBitmapFromHBITMAP(hBmp, nullptr, WICBitmapIgnoreAlpha, &wicBitmap);
    clipGuard.close();
    if (FAILED(bmpHr) || !wicBitmap) {
        return result;
    }

    Microsoft::WRL::ComPtr<IStream> memStream;
    if (FAILED(CreateStreamOnHGlobal(nullptr, TRUE, &memStream)) || !memStream) {
        return result;
    }

    Microsoft::WRL::ComPtr<IWICBitmapEncoder> encoder;
    if (FAILED(wicFactory->CreateEncoder(GUID_ContainerFormatPng, nullptr, &encoder)) || !encoder) {
        return result;
    }
    if (FAILED(encoder->Initialize(memStream.Get(), WICBitmapEncoderNoCache))) {
        return result;
    }

    Microsoft::WRL::ComPtr<IWICBitmapFrameEncode> frame;
    if (FAILED(encoder->CreateNewFrame(&frame, nullptr)) || !frame) {
        return result;
    }
    if (FAILED(frame->Initialize(nullptr)) ||
        FAILED(frame->WriteSource(wicBitmap.Get(), nullptr)) ||
        FAILED(frame->Commit()) ||
        FAILED(encoder->Commit())) {
        return result;
    }

    HGLOBAL hMem = nullptr;
    if (FAILED(GetHGlobalFromStream(memStream.Get(), &hMem)) || !hMem) {
        return result;
    }
    STATSTG stat{};
    if (FAILED(memStream->Stat(&stat, STATFLAG_NONAME))) {
        return result;
    }
    const size_t pngBytes = static_cast<size_t>(stat.cbSize.QuadPart);
    if (pngBytes == 0) {
        return result;
    }
    if (pngBytes > effectiveLimit) {
        result.tooLarge = true;
        result.byteSize = pngBytes;
        result.fileName = "clipboard-screenshot.png";
        return result;
    }

    const void* locked = GlobalLock(hMem);
    if (!locked) {
        return result;
    }
    const std::string b64 = encodeBase64Payload(static_cast<const uint8_t*>(locked), pngBytes);
    GlobalUnlock(hMem);
    if (b64.empty()) {
        return result;
    }

    result.ok = true;
    result.dataUri = "data:image/png;base64," + b64;
    result.fileName = "clipboard-screenshot.png";
    result.byteSize = pngBytes;
    result.kind = "image";
    result.mimeType = "image/png";
    return result;
}

}  // namespace tools3000::core
