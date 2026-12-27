#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PinFileNamingPolicy.h — 贴图自定义备注归一化与三通道导出文件命名纯策略 (SSOT)
//
// 职责:
//   1. normalizePinNote: 归一化单行自定义备注（去首尾空白、换行折叠、UTF-8 字符边界安全截断）；
//   2. sanitizeNoteForFilename: 清洗为 Windows 安全文件名（替换非法字符、去尾点空格、规避 CON..LPT9）；
//   3. buildPinSaveAsFilename: 有备注时优先按备注命名，无备注自动回退 #162 另存为模板；
//   4. buildUniquePathInDirectory: 同名文件自动顺延 "name (2).ext"，严防静默覆写；
//   5. 零 HWND / OpenCV 副作用，支持单元测试 100% 确定性覆盖。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PINFILENAMINGPOLICY_H
#define TOOLS3000_CAPTURE_PINFILENAMINGPOLICY_H

#include "capture/core/CaptureFilenameTemplate.h"

#include <algorithm>
#include <array>
#include <cctype>
#include <cstdint>
#include <filesystem>
#include <string>
#include <string_view>

namespace tools3000::capture {

class PinFileNamingPolicy {
public:
    static constexpr size_t kMaxNoteCodepoints = 120;
    static constexpr size_t kMaxFilenameCodepoints = 80;
    static constexpr int kMaxCollisionSuffix = 9999;

    /// 安全截断 UTF-8 字符串至最多 maxCodepoints 个 Unicode 码点（绝不撕裂多字节汉字）
    static std::string truncateUtf8Codepoints(std::string_view utf8, size_t maxCodepoints) {
        size_t i = 0;
        size_t cp = 0;
        const size_t n = utf8.size();
        while (i < n && cp < maxCodepoints) {
            const uint8_t b = static_cast<uint8_t>(utf8[i]);
            size_t step = 1;
            if ((b & 0x80u) == 0x00u) {
                step = 1;
            } else if ((b & 0xE0u) == 0xC0u) {
                step = 2;
            } else if ((b & 0xF0u) == 0xE0u) {
                step = 3;
            } else if ((b & 0xF8u) == 0xF0u) {
                step = 4;
            }
            if (i + step > n) {
                break;
            }
            i += step;
            ++cp;
        }
        return std::string(utf8.substr(0, i));
    }

    /// 归一化单行贴图备注：折叠内部换行为空格，修剪首尾空白，安全截断至 120 字符
    static std::string normalizePinNote(std::string_view raw) {
        std::string collapsed;
        collapsed.reserve(raw.size());
        bool prevSpace = true;
        for (size_t i = 0; i < raw.size(); ++i) {
            const uint8_t c = static_cast<uint8_t>(raw[i]);
            if (c == '\r' || c == '\n' || c == '\t' || c == ' ') {
                if (!prevSpace) {
                    collapsed.push_back(' ');
                    prevSpace = true;
                }
            } else if (c < 0x20u || c == 0x7Fu) {
                // 跳过不可见 ASCII 控制字符
            } else {
                collapsed.push_back(static_cast<char>(c));
                prevSpace = false;
            }
        }
        while (!collapsed.empty() && collapsed.back() == ' ') {
            collapsed.pop_back();
        }
        return truncateUtf8Codepoints(collapsed, kMaxNoteCodepoints);
    }

    /// 判断是否为 Windows 保留设备名（不区分大小写，如 CON / PRN / AUX / NUL / COM1..9 / LPT1..9）
    static bool isWindowsReservedDeviceName(std::string_view stem) noexcept {
        if (stem.empty() || stem.size() > 4) {
            return false;
        }
        std::string upper;
        upper.reserve(stem.size());
        for (char c : stem) {
            upper.push_back(static_cast<char>(std::toupper(static_cast<unsigned char>(c))));
        }
        static constexpr std::array<std::string_view, 22> kReserved = {
            "CON", "PRN", "AUX", "NUL",
            "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9",
            "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9"
        };
        for (const auto r : kReserved) {
            if (upper == r) return true;
        }
        return false;
    }

    /// 清洗备注文本为 Windows 安全文件主名（不含扩展名）；若清洗后无有效字符则返回空串
    static std::string sanitizeNoteForFilename(std::string_view noteUtf8) {
        const std::string norm = normalizePinNote(noteUtf8);
        if (norm.empty()) {
            return {};
        }
        std::string out;
        out.reserve(norm.size());
        bool prevUnderscore = false;
        for (char ch : norm) {
            const uint8_t u = static_cast<uint8_t>(ch);
            const bool illegal = (u < 0x20u) ||
                ch == '\\' || ch == '/' || ch == ':' || ch == '*' ||
                ch == '?' || ch == '"' || ch == '<' || ch == '>' || ch == '|';
            if (illegal) {
                if (!prevUnderscore && !out.empty()) {
                    out.push_back('_');
                    prevUnderscore = true;
                }
            } else {
                out.push_back(ch);
                prevUnderscore = (ch == '_');
            }
        }
        auto trimEdges = [](std::string& s) {
            size_t b = 0;
            while (b < s.size() && (s[b] == ' ' || s[b] == '.' || s[b] == '_')) ++b;
            size_t e = s.size();
            while (e > b && (s[e - 1] == ' ' || s[e - 1] == '.' || s[e - 1] == '_')) --e;
            s = s.substr(b, e - b);
        };
        trimEdges(out);
        if (out.empty()) {
            return {};
        }
        out = truncateUtf8Codepoints(out, kMaxFilenameCodepoints);
        trimEdges(out);
        if (out.empty()) {
            return {};
        }
        if (isWindowsReservedDeviceName(out)) {
            out.push_back('_');
        }
        return out;
    }

    /// 生成贴图另存为/导出默认文件名（UTF-8，含扩展名）：
    /// 有有效备注时优先使用 "<sanitizedNote>.<ext>"；否则回退 #162/#483 另存为模板。
    static std::string buildPinExportFilename(std::string_view noteUtf8,
                                              std::string_view saveAsTemplate,
                                              std::string_view legacyTemplate,
                                              std::string_view fallbackPrefix,
                                              std::string_view ext,
                                              std::string_view appName = {},
                                              std::string_view windowTitle = {},
                                              int width = 0,
                                              int height = 0) {
        std::string cleanExt(ext);
        while (!cleanExt.empty() && cleanExt.front() == '.') {
            cleanExt.erase(cleanExt.begin());
        }
        if (cleanExt.empty()) {
            cleanExt = "png";
        }
        const std::string safeStem = sanitizeNoteForFilename(noteUtf8);
        if (!safeStem.empty()) {
            return safeStem + "." + cleanExt;
        }
        return formatSaveAsCaptureFilenameNow(
            saveAsTemplate, legacyTemplate, fallbackPrefix, cleanExt,
            appName, windowTitle, width, height);
    }

    /// 在指定目录内构造防覆写唯一文件路径（已存在则自动顺延 "stem (2).ext", "stem (3).ext"...）
    static std::filesystem::path buildUniquePathInDirectory(
        const std::filesystem::path& dir,
        const std::wstring& stemWithoutExt,
        const std::wstring& dotExt) {
        const std::wstring safeExt = (!dotExt.empty() && dotExt.front() == L'.')
            ? dotExt
            : (dotExt.empty() ? std::wstring(L".png") : (L"." + dotExt));
        std::error_code ec;
        std::filesystem::path candidate = dir / (stemWithoutExt + safeExt);
        if (!std::filesystem::exists(candidate, ec)) {
            return candidate;
        }
        for (int n = 2; n <= kMaxCollisionSuffix; ++n) {
            candidate = dir / (stemWithoutExt + L" (" + std::to_wstring(n) + L")" + safeExt);
            ec.clear();
            if (!std::filesystem::exists(candidate, ec)) {
                return candidate;
            }
        }
        return dir / (stemWithoutExt + L"_export" + safeExt);
    }
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_PINFILENAMINGPOLICY_H
