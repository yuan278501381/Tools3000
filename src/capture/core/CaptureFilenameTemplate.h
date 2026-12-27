#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureFilenameTemplate.h — 截图/录屏自定义自动保存文件名模板引擎 (纯头文件 SSOT)
//
// 职责:
//   1. 支持占位符 {date} / {time} / {datetime} / {app} / {window} / {seq} 单遍安全展开；
//   2. 严格净化 Windows 非法字符、控制字符、目录穿越 (/, \, ..) 与保留设备名 (CON..LPT9)；
//   3. 按 UTF-8 码点安全截断，杜绝截断多字节中文字符产生乱码；
//   4. 提供线程安全、跨日自动归 1 的原子递增序号生成器与同目录重名防覆写路径解析。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTUREFILENAMETEMPLATE_H
#define TOOLS3000_CAPTURE_CAPTUREFILENAMETEMPLATE_H

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <ctime>
#include <filesystem>
#include <string>
#include <string_view>

namespace tools3000::capture {

/// 自动保存文件名模板渲染上下文
struct FilenameTemplateContext {
    std::tm localTime{};
    int milliseconds = 0;
    std::string appName;                   // 进程名（可含或不含 .exe），空时回退 "Desktop"
    std::string windowTitle;               // 来源窗口标题（自动限长 48 字符），空时回退 "Screen"
    int sequenceNumber = 1;                // 当日或会话 3 位零填充递增序号 (001, 002...)
    std::string defaultPrefix = "Tools3000"; // 截图默认 "Tools3000"，录屏默认 "Tools3000_Rec"
    int width = 0;                         // 截图/图像宽度像素（{w}/{width} 占位符）
    int height = 0;                        // 截图/图像高度像素（{h}/{height} 占位符）
};

inline constexpr const char* kDefaultCaptureFilenameTemplate = "Tools3000_{datetime}";
inline constexpr const char* kCaptureFilenameTemplateConfigKey = "/capture/filenameTemplate";
inline constexpr const char* kCaptureSaveAsFilenameTemplateConfigKey = "/capture/saveAsFilenameTemplate";
inline constexpr const char* kCaptureSaveAsTemplateMigratedV1Key = "/capture/saveAsTemplateMigratedV1";

namespace filename_template_detail {

inline bool isAsciiSpace(unsigned char c) noexcept {
    return c == ' ' || c == '\t' || c == '\r' || c == '\n' || c == '\v' || c == '\f';
}

inline bool isWindowsIllegalChar(unsigned char c) noexcept {
    if (c < 0x20u || c == 0x7Fu) {
        return true;
    }
    switch (c) {
        case '<':
        case '>':
        case ':':
        case '"':
        case '/':
        case '\\':
        case '|':
        case '?':
        case '*':
            return true;
        default:
            return false;
    }
}

inline char asciiToUpper(char c) noexcept {
    return (c >= 'a' && c <= 'z') ? static_cast<char>(c - 'a' + 'A') : c;
}

inline bool asciiEqualsIgnoreCase(std::string_view a, std::string_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (asciiToUpper(a[i]) != asciiToUpper(b[i])) {
            return false;
        }
    }
    return true;
}

inline bool isWindowsReservedDeviceName(std::string_view stem) noexcept {
    // Windows 保留设备名不区分大小写，且忽略首个点号之后的任意后缀（如 CON.png / nul.txt）
    const size_t dotPos = stem.find('.');
    std::string_view base = (dotPos == std::string_view::npos) ? stem : stem.substr(0, dotPos);
    while (!base.empty() && base.back() == ' ') {
        base.remove_suffix(1);
    }
    if (base.size() < 3 || base.size() > 4) {
        return false;
    }
    std::string upper;
    upper.reserve(base.size());
    for (char c : base) {
        upper.push_back(asciiToUpper(c));
    }
    if (upper == "CON" || upper == "PRN" || upper == "AUX" || upper == "NUL") {
        return true;
    }
    if (upper.size() == 4) {
        if ((upper.compare(0, 3, "COM") == 0 || upper.compare(0, 3, "LPT") == 0) &&
            upper[3] >= '1' && upper[3] <= '9') {
            return true;
        }
    }
    return false;
}

inline std::string avoidWindowsReservedDeviceName(std::string value) {
    if (value.empty() || !isWindowsReservedDeviceName(value)) {
        return value;
    }
    const size_t dotPos = value.find('.');
    if (dotPos == std::string::npos) {
        value.push_back('_');
    } else {
        value.insert(dotPos, 1, '_');
    }
    return value;
}

/// 按 UTF-8 码点数量安全截断字符串，绝不劈断多字节 UTF-8 序列
inline std::string truncateUtf8CodePoints(std::string_view input, size_t maxChars) {
    if (maxChars == 0 || input.empty()) {
        return std::string(input);
    }
    size_t bytePos = 0;
    size_t codePoints = 0;
    const size_t n = input.size();
    while (bytePos < n && codePoints < maxChars) {
        const unsigned char lead = static_cast<unsigned char>(input[bytePos]);
        size_t seqLen = 1;
        if ((lead & 0x80u) == 0u) {
            seqLen = 1;
        } else if ((lead & 0xE0u) == 0xC0u) {
            seqLen = 2;
        } else if ((lead & 0xF0u) == 0xE0u) {
            seqLen = 3;
        } else if ((lead & 0xF8u) == 0xF0u) {
            seqLen = 4;
        }
        if (bytePos + seqLen > n) {
            break;
        }
        bytePos += seqLen;
        ++codePoints;
    }
    return std::string(input.substr(0, bytePos));
}

inline std::string stripDotDotSequences(std::string value) {
    size_t pos = 0;
    while ((pos = value.find("..", pos)) != std::string::npos) {
        size_t end = pos + 2;
        while (end < value.size() && value[end] == '.') {
            ++end;
        }
        value.erase(pos, end - pos);
    }
    return value;
}

inline std::string stripTrailingExe(std::string_view raw) {
    // 剥离路径前缀（若调用方传入完整路径）与末尾 .exe
    const size_t slashPos = raw.find_last_of("/\\");
    if (slashPos != std::string_view::npos) {
        raw.remove_prefix(slashPos + 1);
    }
    if (raw.size() > 4 && asciiEqualsIgnoreCase(raw.substr(raw.size() - 4), ".exe")) {
        raw.remove_suffix(4);
    }
    return std::string(raw);
}

inline std::tm resolveEffectiveLocalTime(const std::tm& input) noexcept {
    if (input.tm_year == 0 && input.tm_mon == 0 && input.tm_mday == 0 &&
        input.tm_hour == 0 && input.tm_min == 0 && input.tm_sec == 0) {
        std::tm lt{};
        const auto now = std::chrono::system_clock::now();
        const auto t = std::chrono::system_clock::to_time_t(now);
        localtime_s(&lt, &t);
        return lt;
    }
    return input;
}

inline std::string sanitizeExtension(std::string_view extension) {
    while (!extension.empty() && (extension.front() == '.' || isAsciiSpace(static_cast<unsigned char>(extension.front())))) {
        extension.remove_prefix(1);
    }
    std::string out;
    out.reserve(extension.size());
    for (char ch : extension) {
        const unsigned char uc = static_cast<unsigned char>(ch);
        if ((uc >= 'a' && uc <= 'z') || (uc >= 'A' && uc <= 'Z') || (uc >= '0' && uc <= '9')) {
            out.push_back(static_cast<char>((uc >= 'A' && uc <= 'Z') ? (uc - 'A' + 'a') : uc));
        }
    }
    if (out.empty()) {
        out = "png";
    }
    return out;
}

}  // namespace filename_template_detail

/// 净化单个文件名令牌：
/// - 剔除 Windows 非法字符 (<>:"/\|?*) 与控制字符 (0x00..0x1F, 0x7F)
/// - 防目录穿越（清除 ".."）
/// - 折叠连续空白与下划线为单个 '_'
/// - 剥离首尾点号、空格与多余下划线
/// - 按 UTF-8 码点限长 maxChars（避免截断多字节中文字符）
/// - 避开 Windows 保留设备名 (CON/PRN/AUX/NUL/COM1..9/LPT1..9)
[[nodiscard]] inline std::string sanitizeFilenameToken(std::string_view raw, size_t maxChars = 48) {
    using namespace filename_template_detail;
    if (raw.empty()) {
        return {};
    }

    std::string filtered;
    filtered.reserve(raw.size());
    bool lastWasSeparator = false;
    for (char ch : raw) {
        const unsigned char uc = static_cast<unsigned char>(ch);
        if (isWindowsIllegalChar(uc)) {
            continue;
        }
        if (isAsciiSpace(uc) || ch == '_') {
            if (!filtered.empty() && !lastWasSeparator) {
                filtered.push_back('_');
                lastWasSeparator = true;
            }
            continue;
        }
        filtered.push_back(ch);
        lastWasSeparator = false;
    }

    filtered = stripDotDotSequences(std::move(filtered));

    auto trimEdges = [](std::string& s) {
        size_t start = 0;
        while (start < s.size() && (s[start] == '.' || s[start] == ' ' || s[start] == '_')) {
            ++start;
        }
        size_t end = s.size();
        while (end > start && (s[end - 1] == '.' || s[end - 1] == ' ' || s[end - 1] == '_')) {
            --end;
        }
        if (start > 0 || end < s.size()) {
            s = s.substr(start, end - start);
        }
    };

    trimEdges(filtered);
    if (maxChars > 0) {
        filtered = truncateUtf8CodePoints(filtered, maxChars);
        trimEdges(filtered);
    }
    if (filtered.empty()) {
        return {};
    }
    filtered = avoidWindowsReservedDeviceName(std::move(filtered));
    return filtered;
}

/// 线程安全、跨日自动归 1 的当日递增序号生成器 (1, 2, 3...)
[[nodiscard]] inline int nextDailySequenceNumber(const std::tm* overrideLocalTime = nullptr) noexcept {
    std::tm lt{};
    if (overrideLocalTime) {
        lt = *overrideLocalTime;
    } else {
        const auto now = std::chrono::system_clock::now();
        const auto t = std::chrono::system_clock::to_time_t(now);
        localtime_s(&lt, &t);
    }
    const uint32_t ymd = static_cast<uint32_t>(
        (lt.tm_year + 1900) * 10000 + (lt.tm_mon + 1) * 100 + lt.tm_mday);

    static std::atomic<uint64_t> s_dailySeqState{0};
    uint64_t cur = s_dailySeqState.load(std::memory_order_relaxed);
    for (;;) {
        const uint32_t curDay = static_cast<uint32_t>(cur >> 32);
        const uint32_t curSeq = static_cast<uint32_t>(cur & 0xFFFFFFFFULL);
        const uint32_t nextSeq = (curDay == ymd) ? (curSeq + 1u) : 1u;
        const uint64_t desired = (static_cast<uint64_t>(ymd) << 32) | static_cast<uint64_t>(nextSeq);
        if (s_dailySeqState.compare_exchange_weak(
                cur, desired, std::memory_order_acq_rel, std::memory_order_relaxed)) {
            return static_cast<int>(nextSeq);
        }
    }
}

/// 渲染自定义自动保存文件名（含扩展名，保证绝对安全、零路径穿越、零重扩展名）
/// 支持占位符:
///   {date}       -> YYYYMMDD
///   {time}       -> HHMMSS
///   {datetime}   -> YYYYMMDD_HHMMSS
///   {app}        -> 净化后的进程名（去 .exe，空回退 Desktop）
///   {window}     -> 净化后的窗口标题（限 48 字符，空回退 Screen）
///   {title}      -> {window} 别名（来源窗口标题）
///   {w}/{width}  -> 图像宽度像素
///   {h}/{height} -> 图像高度像素
///   {seq}        -> 3 位零填充递增序号 (001, 002...)
[[nodiscard]] inline std::string formatCaptureFilename(
    std::string_view tmpl,
    const FilenameTemplateContext& ctx,
    std::string_view extension) {
    using namespace filename_template_detail;

    const std::tm lt = resolveEffectiveLocalTime(ctx.localTime);
    char dateBuf[16]{};
    char timeBuf[16]{};
    std::snprintf(dateBuf, sizeof(dateBuf), "%04d%02d%02d",
                  lt.tm_year + 1900, lt.tm_mon + 1, lt.tm_mday);
    std::snprintf(timeBuf, sizeof(timeBuf), "%02d%02d%02d",
                  lt.tm_hour, lt.tm_min, lt.tm_sec);
    const std::string dateStr(dateBuf);
    const std::string timeStr(timeBuf);
    const std::string datetimeStr = dateStr + "_" + timeStr;

    std::string appToken = sanitizeFilenameToken(stripTrailingExe(ctx.appName), 32);
    if (appToken.empty()) {
        appToken = "Desktop";
    }
    std::string windowToken = sanitizeFilenameToken(ctx.windowTitle, 48);
    if (windowToken.empty()) {
        windowToken = "Screen";
    }
    char seqBuf[24]{};
    std::snprintf(seqBuf, sizeof(seqBuf), "%03d", (std::max)(1, ctx.sequenceNumber));
    const std::string seqStr(seqBuf);
    const std::string widthStr = std::to_string((std::max)(0, ctx.width));
    const std::string heightStr = std::to_string((std::max)(0, ctx.height));

    std::string safePrefix = sanitizeFilenameToken(ctx.defaultPrefix, 32);
    if (safePrefix.empty()) {
        safePrefix = "Tools3000";
    }
    const std::string safeExt = sanitizeExtension(extension);

    // 单遍扫描模板展开占位符（天然免疫窗口标题中再嵌套 {date} 引发的二次展开）
    std::string expanded;
    expanded.reserve(tmpl.size() + 64);
    for (size_t i = 0; i < tmpl.size();) {
        if (tmpl[i] == '{') {
            const size_t closePos = tmpl.find('}', i + 1);
            if (closePos != std::string_view::npos && closePos - i <= 16) {
                const std::string_view token = tmpl.substr(i + 1, closePos - i - 1);
                if (token == "date") {
                    expanded += dateStr;
                    i = closePos + 1;
                    continue;
                }
                if (token == "time") {
                    expanded += timeStr;
                    i = closePos + 1;
                    continue;
                }
                if (token == "datetime") {
                    expanded += datetimeStr;
                    i = closePos + 1;
                    continue;
                }
                if (token == "app") {
                    expanded += appToken;
                    i = closePos + 1;
                    continue;
                }
                if (token == "window" || token == "title") {
                    expanded += windowToken;
                    i = closePos + 1;
                    continue;
                }
                if (token == "w" || token == "width") {
                    expanded += widthStr;
                    i = closePos + 1;
                    continue;
                }
                if (token == "h" || token == "height") {
                    expanded += heightStr;
                    i = closePos + 1;
                    continue;
                }
                if (token == "seq") {
                    expanded += seqStr;
                    i = closePos + 1;
                    continue;
                }
            }
        }
        expanded.push_back(tmpl[i]);
        ++i;
    }

    // 终极文件名清洗：防目录穿越 (/, \, ..)、防非法字符、折叠多余连字符/下划线
    std::string cleaned;
    cleaned.reserve(expanded.size());
    for (char ch : expanded) {
        const unsigned char uc = static_cast<unsigned char>(ch);
        if (isWindowsIllegalChar(uc)) {
            continue;
        }
        if (isAsciiSpace(uc)) {
            if (!cleaned.empty() && cleaned.back() != '_' && cleaned.back() != '-') {
                cleaned.push_back('_');
            }
            continue;
        }
        if (ch == '_') {
            if (!cleaned.empty() && cleaned.back() == '-') {
                cleaned.back() = '_';
            } else if (!cleaned.empty() && cleaned.back() != '_') {
                cleaned.push_back('_');
            }
            continue;
        }
        if (ch == '-') {
            if (!cleaned.empty() && (cleaned.back() == '-' || cleaned.back() == '_')) {
                continue;
            }
            cleaned.push_back('-');
            continue;
        }
        cleaned.push_back(ch);
    }

    cleaned = stripDotDotSequences(std::move(cleaned));

    auto trimFilenameEdges = [](std::string& s) {
        size_t start = 0;
        while (start < s.size() && (s[start] == '.' || s[start] == ' ' || s[start] == '_' || s[start] == '-')) {
            ++start;
        }
        size_t end = s.size();
        while (end > start && (s[end - 1] == '.' || s[end - 1] == ' ' || s[end - 1] == '_' || s[end - 1] == '-')) {
            --end;
        }
        if (start > 0 || end < s.size()) {
            s = s.substr(start, end - start);
        }
    };

    trimFilenameEdges(cleaned);
    cleaned = truncateUtf8CodePoints(cleaned, 180);
    trimFilenameEdges(cleaned);

    // 若用户已在模板末尾显式携带相同扩展名（如 .png），先剥离以免拼接重复扩展名
    const std::string dotExt = "." + safeExt;
    if (cleaned.size() > dotExt.size() &&
        asciiEqualsIgnoreCase(std::string_view(cleaned).substr(cleaned.size() - dotExt.size()), dotExt)) {
        cleaned.erase(cleaned.size() - dotExt.size());
        trimFilenameEdges(cleaned);
    }

    if (cleaned.empty()) {
        cleaned = safePrefix + "_" + datetimeStr;
    }

    cleaned = avoidWindowsReservedDeviceName(std::move(cleaned));
    return cleaned + dotExt;
}

/// 另存为对话框默认文件名生成 SSOT (Issue #162)：
/// 优先采用 saveAsTemplate；为空时回退 autoSaveTemplate；均为空或等于默认 "Tools3000_{datetime}" 且
/// defaultPrefix != "Tools3000"（如长截图 "Tools3000_LongCapture"）时，自动生成 "<prefix>_{datetime}"
/// 避免覆盖历史文件；用户自定义任意占位符模板时 100% 尊重用户规则。
[[nodiscard]] inline std::string formatSaveAsCaptureFilename(
    std::string_view configuredSaveAsTemplate,
    std::string_view fallbackAutoSaveTemplate,
    const FilenameTemplateContext& ctx,
    std::string_view extension) {
    using namespace filename_template_detail;
    auto trimCopy = [](std::string_view sv) -> std::string {
        while (!sv.empty() && isAsciiSpace(static_cast<unsigned char>(sv.front()))) sv.remove_prefix(1);
        while (!sv.empty() && isAsciiSpace(static_cast<unsigned char>(sv.back()))) sv.remove_suffix(1);
        return std::string(sv);
    };

    std::string effectiveTmpl = trimCopy(configuredSaveAsTemplate);
    if (effectiveTmpl.empty()) {
        effectiveTmpl = trimCopy(fallbackAutoSaveTemplate);
    }
    if (effectiveTmpl.empty() || effectiveTmpl == "Tools3000_{datetime}") {
        const std::string prefix = ctx.defaultPrefix.empty() ? "Tools3000" : ctx.defaultPrefix;
        effectiveTmpl = prefix + "_{datetime}";
    }
    return formatCaptureFilename(effectiveTmpl, ctx, extension);
}

/// 判定旧版被默认落盘的 "Tools3000_{datetime}" 是否需要一次性迁移为空串（以继承 /capture/filenameTemplate）(#483)
[[nodiscard]] inline bool shouldMigrateLegacySaveAsTemplate(
    bool alreadyMigrated,
    std::string_view storedSaveAsTemplate) noexcept {
    if (alreadyMigrated) {
        return false;
    }
    while (!storedSaveAsTemplate.empty() &&
           filename_template_detail::isAsciiSpace(static_cast<unsigned char>(storedSaveAsTemplate.front()))) {
        storedSaveAsTemplate.remove_prefix(1);
    }
    while (!storedSaveAsTemplate.empty() &&
           filename_template_detail::isAsciiSpace(static_cast<unsigned char>(storedSaveAsTemplate.back()))) {
        storedSaveAsTemplate.remove_suffix(1);
    }
    return filename_template_detail::asciiEqualsIgnoreCase(
        storedSaveAsTemplate, kDefaultCaptureFilenameTemplate);
}

/// 幂等一次性迁移并读取另存为命名模板（空串 = 自动沿用 /capture/filenameTemplate）(#483)
template <typename ConfigT>
[[nodiscard]] inline std::string loadConfiguredSaveAsFilenameTemplate(ConfigT& cfg) {
    const bool migrated = cfg.template get<bool>(kCaptureSaveAsTemplateMigratedV1Key, false);
    std::string val = cfg.template get<std::string>(kCaptureSaveAsFilenameTemplateConfigKey, "");
    if (!migrated) {
        if (shouldMigrateLegacySaveAsTemplate(false, val)) {
            val.clear();
            cfg.template set<std::string>(kCaptureSaveAsFilenameTemplateConfigKey, "");
        }
        cfg.template set<bool>(kCaptureSaveAsTemplateMigratedV1Key, true);
    }
    return val;
}

/// 使用当前系统本地时间构造另存为默认文件名（UTF-8），供各另存为弹窗一行复用
[[nodiscard]] inline std::string formatSaveAsCaptureFilenameNow(
    std::string_view configuredSaveAsTemplate,
    std::string_view fallbackAutoSaveTemplate,
    std::string_view defaultPrefix,
    std::string_view extension,
    std::string_view appName = {},
    std::string_view windowTitle = {},
    int width = 0,
    int height = 0) {
    const auto now = std::chrono::system_clock::now();
    const auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(now.time_since_epoch()) % 1000;
    const std::time_t tt = std::chrono::system_clock::to_time_t(now);
    std::tm lt{};
    localtime_s(&lt, &tt);
    FilenameTemplateContext ctx{};
    ctx.localTime = lt;
    ctx.milliseconds = static_cast<int>(ms.count());
    ctx.appName = std::string(appName);
    ctx.windowTitle = std::string(windowTitle);
    ctx.sequenceNumber = nextDailySequenceNumber(&lt);
    ctx.defaultPrefix = std::string(defaultPrefix);
    ctx.width = width;
    ctx.height = height;
    return formatSaveAsCaptureFilename(configuredSaveAsTemplate, fallbackAutoSaveTemplate, ctx, extension);
}

/// 读取配置（含 #483 一次性旧默认值迁移）并生成另存为默认文件名 (SSOT 便捷入口)
template <typename ConfigT>
[[nodiscard]] inline std::string formatConfiguredSaveAsFilenameNow(
    ConfigT& cfg,
    std::string_view defaultPrefix,
    std::string_view extension,
    std::string_view appName = {},
    std::string_view windowTitle = {},
    int width = 0,
    int height = 0) {
    return formatSaveAsCaptureFilenameNow(
        loadConfiguredSaveAsFilenameTemplate(cfg),
        cfg.template get<std::string>(kCaptureFilenameTemplateConfigKey, kDefaultCaptureFilenameTemplate),
        defaultPrefix, extension, appName, windowTitle, width, height);
}

/// 在目标目录中解析不重名文件路径：若目标文件已存在，依次在扩展名前追加 _2 / _3 ... 防止覆写
[[nodiscard]] inline std::filesystem::path resolveUniqueCaptureFilePath(
    const std::filesystem::path& directory,
    const std::filesystem::path& desiredFileName) {
    const std::filesystem::path basePath = directory / desiredFileName;
    std::error_code ec;
    if (!std::filesystem::exists(basePath, ec) || ec) {
        return basePath;
    }

    const std::filesystem::path stem = desiredFileName.stem();
    const std::filesystem::path ext = desiredFileName.extension();
    for (int suffix = 2; suffix <= 9999; ++suffix) {
        std::filesystem::path candidateName = stem;
        candidateName += L"_" + std::to_wstring(suffix);
        candidateName += ext;
        const std::filesystem::path candidate = directory / candidateName;
        ec.clear();
        if (!std::filesystem::exists(candidate, ec) || ec) {
            return candidate;
        }
    }
    return basePath;
}

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_CAPTUREFILENAMETEMPLATE_H
