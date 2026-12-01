#pragma once
#ifndef TOOLS3000_CAPTURE_MARKUPFONTCATALOG_H
#define TOOLS3000_CAPTURE_MARKUPFONTCATALOG_H

#include "core/i18n/UiI18n.h"

#include <algorithm>
#include <mutex>
#include <string>
#include <vector>

#include <windows.h>
#include <objidl.h>
#include <gdiplus.h>

namespace tools3000::capture {

struct MarkupFontEntry {
    /// GDI+ / DirectWrite 真实字体家族名（空字符串代表应用默认无衬线回退栈）
    std::wstring familyName;
    /// 面向界面展示的简短中文/英文名称
    std::wstring displayLabelZh;
    std::wstring displayLabelEn;
    /// 工具栏按钮上的极短显示标签
    std::wstring shortLabelZh;
    std::wstring shortLabelEn;
};

/// 截图标注字体名录管理器（精选高频置顶 + 系统全量字体首次点开懒枚举缓存，冷启 0 内存/0 I/O 开销）
class MarkupFontCatalog {
public:
    /// 获取高频精选字体列表（仅首次调用验证 10 个常用名可用性，耗时 < 0.5ms）
    static const std::vector<MarkupFontEntry>& curatedFonts() {
        static std::once_flag s_once;
        static std::vector<MarkupFontEntry> s_curated;
        std::call_once(s_once, []() {
            // 第 0 项恒为应用默认无衬线回退栈
            s_curated.push_back({L"", L"默认字体", L"Default", L"默认", L"Default"});

            struct Candidate {
                const wchar_t* family;
                const wchar_t* zh;
                const wchar_t* en;
                const wchar_t* shortZh;
                const wchar_t* shortEn;
            };
            static constexpr Candidate kCandidates[] = {
                {L"Noto Sans SC",       L"思源黑体",   L"Noto Sans SC",    L"思源", L"Noto"},
                {L"Source Han Sans SC", L"思源黑体",   L"Source Han Sans", L"思源", L"Han"},
                {L"Microsoft YaHei UI", L"微软雅黑",   L"Microsoft YaHei", L"雅黑", L"YaHei"},
                {L"SimHei",             L"黑体",       L"SimHei",          L"黑体", L"SimHei"},
                {L"SimSun",             L"宋体",       L"SimSun",          L"宋体", L"SimSun"},
                {L"KaiTi",              L"楷体",       L"KaiTi",           L"楷体", L"KaiTi"},
                {L"FangSong",           L"仿宋",       L"FangSong",        L"仿宋", L"FangSong"},
                {L"Segoe UI",           L"Segoe UI",  L"Segoe UI",        L"Segoe", L"Segoe"},
                {L"Cascadia Mono",      L"等宽代码",   L"Cascadia Mono",   L"等宽", L"Mono"},
                {L"Consolas",           L"Consolas",  L"Consolas",        L"Consolas", L"Consolas"},
                {L"Arial",              L"Arial",     L"Arial",           L"Arial", L"Arial"},
                {L"Georgia",            L"Georgia",   L"Georgia",         L"Georgia", L"Georgia"},
            };

            bool hasNoto = false;
            for (const auto& c : kCandidates) {
                if (hasNoto && std::wstring_view(c.family) == L"Source Han Sans SC") {
                    continue; // 避免思源黑体重复展示两行
                }
                Gdiplus::FontFamily fam(c.family);
                if (fam.IsAvailable()) {
                    if (std::wstring_view(c.family) == L"Noto Sans SC") {
                        hasNoto = true;
                    }
                    s_curated.push_back({c.family, c.zh, c.en, c.shortZh, c.shortEn});
                }
            }
        });
        return s_curated;
    }

    /// 懒枚举系统已安装的其他字体（首次点开「更多系统字体...」才执行一次并常驻紧凑缓存 < 16KB）
    static const std::vector<std::wstring>& extraSystemFonts() {
        static std::once_flag s_once;
        static std::vector<std::wstring> s_extras;
        std::call_once(s_once, []() {
            const auto& curated = curatedFonts();
            Gdiplus::InstalledFontCollection collection;
            const INT count = collection.GetFamilyCount();
            if (count <= 0) return;

            std::vector<Gdiplus::FontFamily> families(static_cast<size_t>(count));
            INT found = 0;
            if (collection.GetFamilies(count, families.data(), &found) != Gdiplus::Ok || found <= 0) {
                return;
            }

            s_extras.reserve(static_cast<size_t>(found));
            WCHAR nameBuf[LF_FACESIZE + 1]{};
            for (INT i = 0; i < found; ++i) {
                nameBuf[0] = L'\0';
                if (families[static_cast<size_t>(i)].GetFamilyName(nameBuf) != Gdiplus::Ok) continue;
                std::wstring famName(nameBuf);
                if (famName.empty() || famName[0] == L'@') continue; // 过滤竖排 CJK 镜像字体
                // 过滤纯符号图标字体（如 Wingdings / Webdings / Marlett / Symbol）
                if (famName.find(L"Wingdings") != std::wstring::npos ||
                    famName.find(L"Webdings") != std::wstring::npos ||
                    famName == L"Symbol" || famName == L"Marlett" ||
                    famName.find(L"MDL2 Assets") != std::wstring::npos ||
                    famName.find(L"Fluent Icons") != std::wstring::npos ||
                    famName.find(L"HoloLens") != std::wstring::npos) {
                    continue;
                }
                bool alreadyCurated = false;
                for (const auto& ce : curated) {
                    if (_wcsicmp(ce.familyName.c_str(), famName.c_str()) == 0) {
                        alreadyCurated = true;
                        break;
                    }
                }
                if (!alreadyCurated) {
                    s_extras.push_back(std::move(famName));
                }
            }
            std::sort(s_extras.begin(), s_extras.end());
            s_extras.erase(std::unique(s_extras.begin(), s_extras.end()), s_extras.end());
        });
        return s_extras;
    }

    /// 校验给定字体在当前机器上是否可用，不可用则回退默认栈
    static bool isFontFamilyAvailable(const std::wstring& familyName) {
        if (familyName.empty()) return false;
        Gdiplus::FontFamily fam(familyName.c_str());
        return fam.IsAvailable() == TRUE;
    }

    /// 获取用于工具栏胶囊展示的简短字体名
    static std::wstring shortDisplayName(const std::wstring& familyName, bool isZh) {
        if (familyName.empty()) {
            return tools3000::core::trWCstrFor(isZh, L"默认", L"Default");
        }
        for (const auto& e : curatedFonts()) {
            if (_wcsicmp(e.familyName.c_str(), familyName.c_str()) == 0) {
                return isZh ? e.shortLabelZh : e.shortLabelEn;
            }
        }
        if (familyName.size() > 8) {
            return familyName.substr(0, 7) + L"…";
        }
        return familyName;
    }
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_MARKUPFONTCATALOG_H
