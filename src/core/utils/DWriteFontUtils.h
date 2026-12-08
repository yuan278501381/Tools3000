#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// DWriteFontUtils.h — DirectWrite 真实已安装字体探测与原生浮层语言判定单一事实源
//
// 工程背景:
//   IDWriteFactory::CreateTextFormat 即便传入系统不存在的字体名也会恒定返回 S_OK，
//   在光栅化阶段回退至粗糙的底层字符映射表。本工具通过 GetSystemFontCollection
//   与 FindFamilyName 验证真实安装状态，确保中英混排基线与字重浑然一体。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_DWRITEFONTUTILS_H
#define TOOLS3000_CORE_UTILS_DWRITEFONTUTILS_H

#include "core/config/ConfigManager.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <dwrite.h>
#include <wrl/client.h>
#include <string>

#ifndef TPM_LAYOUTRTL
#define TPM_LAYOUTRTL 0x8000L
#endif

namespace tools3000::core {

/// 读取当前配置的界面字体偏好：true 表示显式使用系统默认微软雅黑/Segoe UI，不探测本地思源黑体
inline bool isSystemUiFontPreferred() noexcept {
    try {
        const std::string pref = ConfigManager::instance().get<std::string>("/general/fontFamily", "auto");
        return pref == "system" || pref == "yahei";
    } catch (...) {
        return false;
    }
}

/// 校验某个已安装字族是否真实包含清晰可用的 Medium (500) 及以上原生字重，
/// 杜绝用户本机只安装了思源黑体 Thin/ExtraLight 或残缺字重导致原生浮层文字发虚 (#138)。
inline bool fontFamilyHasNativeMediumWeight(IDWriteFontCollection* fontCollection,
                                            const wchar_t* familyName) noexcept {
    if (!fontCollection || !familyName || !*familyName) return false;
    UINT32 index = 0;
    BOOL exists = FALSE;
    if (FAILED(fontCollection->FindFamilyName(familyName, &index, &exists)) || !exists) {
        return false;
    }
    Microsoft::WRL::ComPtr<IDWriteFontFamily> family;
    if (FAILED(fontCollection->GetFontFamily(index, &family)) || !family) {
        return false;
    }
    Microsoft::WRL::ComPtr<IDWriteFont> matched;
    if (FAILED(family->GetFirstMatchingFont(
            DWRITE_FONT_WEIGHT_MEDIUM,
            DWRITE_FONT_STRETCH_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            &matched)) || !matched) {
        return false;
    }
    const DWRITE_FONT_WEIGHT actualWeight = matched->GetWeight();
    const DWRITE_FONT_SIMULATIONS sims = matched->GetSimulations();
    return actualWeight >= DWRITE_FONT_WEIGHT_MEDIUM && sims == DWRITE_FONT_SIMULATIONS_NONE;
}

/// 判断给定候选字族名是否属于易被用户本机残缺极细变体污染的思源黑体系字族
inline bool isLocalSourceHanFamily(const wchar_t* familyName) noexcept {
    if (!familyName) return false;
    return wcscmp(familyName, L"Noto Sans SC") == 0 ||
           wcscmp(familyName, L"Source Han Sans SC") == 0 ||
           wcscmp(familyName, L"Source Han Sans CN") == 0;
}

/// 探测系统真实已安装的无衬线 UI 字体家族（按当前 16 语种与字体偏好智能优选原生字体，0 安装包膨胀）
inline const wchar_t* resolveInstalledUiFontFamily(IDWriteFactory* dwriteFactory) noexcept {
    const UiLanguage lang = UiI18n::getEffectiveLanguage();
    const bool preferSystem = isSystemUiFontPreferred();
    auto findFirstInstalled = [&](const wchar_t* const* candidates, std::size_t count, const wchar_t* fallback) noexcept {
        if (dwriteFactory) {
            Microsoft::WRL::ComPtr<IDWriteFontCollection> fontCollection;
            if (SUCCEEDED(dwriteFactory->GetSystemFontCollection(fontCollection.GetAddressOf(), FALSE)) && fontCollection) {
                for (std::size_t i = 0; i < count; ++i) {
                    const wchar_t* candidate = candidates[i];
                    if (isLocalSourceHanFamily(candidate)) {
                        if (preferSystem) continue;
                        if (!fontFamilyHasNativeMediumWeight(fontCollection.Get(), candidate)) continue;
                        return candidate;
                    }
                    UINT32 index = 0;
                    BOOL exists = FALSE;
                    if (SUCCEEDED(fontCollection->FindFamilyName(candidate, &index, &exists)) && exists) {
                        return candidate;
                    }
                }
            }
        }
        return fallback;
    };

    switch (lang) {
        case UiLanguage::ZhTW: {
            static constexpr const wchar_t* kTw[] = {
                L"Microsoft JhengHei UI", L"Noto Sans TC", L"Segoe UI Variable Text", L"Segoe UI", L"Microsoft YaHei UI"
            };
            return findFirstInstalled(kTw, std::size(kTw), L"Microsoft JhengHei UI");
        }
        case UiLanguage::JaJP: {
            static constexpr const wchar_t* kJa[] = {
                L"Yu Gothic UI", L"Meiryo UI", L"Noto Sans JP", L"Segoe UI Variable Text", L"Segoe UI"
            };
            return findFirstInstalled(kJa, std::size(kJa), L"Yu Gothic UI");
        }
        case UiLanguage::KoKR: {
            static constexpr const wchar_t* kKo[] = {
                L"Malgun Gothic", L"Noto Sans KR", L"Segoe UI Variable Text", L"Segoe UI"
            };
            return findFirstInstalled(kKo, std::size(kKo), L"Malgun Gothic");
        }
        case UiLanguage::ArSA: {
            static constexpr const wchar_t* kAr[] = {
                L"Segoe UI", L"Tahoma", L"Segoe UI Variable Text", L"Arial"
            };
            return findFirstInstalled(kAr, std::size(kAr), L"Segoe UI");
        }
        case UiLanguage::EnUS:
        case UiLanguage::RuRU:
        case UiLanguage::PtBR:
        case UiLanguage::EsES:
        case UiLanguage::DeDE:
        case UiLanguage::FrFR:
        case UiLanguage::PlPL:
        case UiLanguage::TrTR:
        case UiLanguage::ViVN:
        case UiLanguage::ItIT:
        case UiLanguage::IdID: {
            static constexpr const wchar_t* kLatinCyr[] = {
                L"Segoe UI Variable Text", L"Segoe UI", L"Microsoft YaHei UI"
            };
            return findFirstInstalled(kLatinCyr, std::size(kLatinCyr), L"Segoe UI");
        }
        case UiLanguage::ZhCN:
        default: {
            if (preferSystem) {
                static constexpr const wchar_t* kZhSystem[] = {
                    L"Microsoft YaHei UI", L"Segoe UI Variable Text", L"Segoe UI"
                };
                return findFirstInstalled(kZhSystem, std::size(kZhSystem), L"Microsoft YaHei UI");
            }
            static constexpr const wchar_t* kZh[] = {
                L"Noto Sans SC", L"Source Han Sans SC", L"Microsoft YaHei UI", L"Segoe UI Variable Text", L"Segoe UI"
            };
            return findFirstInstalled(kZh, std::size(kZh), L"Microsoft YaHei UI");
        }
    }
}

/// 返回供 DirectWrite CreateTextFormat 使用的当前有效 BCP-47 区域名（保障 16 语种本地字形整形）
inline const wchar_t* resolveInstalledUiLocaleNameW() noexcept {
    return UiI18n::toLocaleNameW(UiI18n::getEffectiveLanguage());
}

/// 判断当前有效 UI 语种是否为 RTL（如 ar-SA）
inline bool isUiRtl() noexcept {
    return UiI18n::isEffectiveLanguageRtl();
}

/// 按当前有效 UI 语种为 DirectWrite 文本格式施加阅读方向（RTL 下切换为 RIGHT_TO_LEFT）
inline void applyUiReadingDirection(IDWriteTextFormat* fmt) noexcept {
    if (!fmt) return;
    fmt->SetReadingDirection(
        isUiRtl() ? DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
                  : DWRITE_READING_DIRECTION_LEFT_TO_RIGHT);
}

/// 为 Win32 原生弹出菜单 (TrackPopupMenu/TrackPopupMenuEx) 解析 RTL 自适应水平对齐与布局标志
inline UINT resolvePopupMenuAlignFlags(UINT baseLtrFlags = TPM_LEFTALIGN) noexcept {
    return isUiRtl() ? (TPM_RIGHTALIGN | TPM_LAYOUTRTL) : baseLtrFlags;
}

/// 为 Win32 MessageBoxW 解析 RTL 阅读与右对齐标志
inline UINT resolveMessageBoxRtlFlags() noexcept {
    return isUiRtl() ? (MB_RTLREADING | MB_RIGHT) : 0u;
}

/// 探测系统真实已安装的现代等宽字体家族（仅用于纯英文/数字码值展示；含中文文案请使用 resolveInstalledUiFontFamily）
inline const wchar_t* resolveInstalledMonoFontFamily(IDWriteFactory* dwriteFactory) noexcept {
    if (dwriteFactory) {
        Microsoft::WRL::ComPtr<IDWriteFontCollection> fontCollection;
        if (SUCCEEDED(dwriteFactory->GetSystemFontCollection(fontCollection.GetAddressOf(), FALSE)) && fontCollection) {
            static constexpr const wchar_t* kMonoCandidates[] = {
                L"Cascadia Code",
                L"Cascadia Mono",
                L"Consolas",
                L"Microsoft YaHei UI"
            };
            for (const wchar_t* candidate : kMonoCandidates) {
                UINT32 index = 0;
                BOOL exists = FALSE;
                if (SUCCEEDED(fontCollection->FindFamilyName(candidate, &index, &exists)) && exists) {
                    return candidate;
                }
            }
        }
    }
    return L"Consolas";
}

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_DWRITEFONTUTILS_H
