#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// TranslationInternal.h — 翻译服务内部跨编译单元共享辅助声明（禁止外部模块引用）
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_TRANSLATE_TRANSLATIONINTERNAL_H
#define TOOLS3000_CORE_TRANSLATE_TRANSLATIONINTERNAL_H

#include "core/translate/TranslationTypes.h"

#include <string>
#include <string_view>
#include <vector>

namespace tools3000::core::translate::internal {

std::string trimAscii(std::string_view sv);
std::string toLowerAscii(std::string_view sv);

std::string normalizePromptPreset(std::string_view raw);

std::vector<std::string> sanitizeCompareEngines(
    const std::vector<std::string>& rawList,
    const std::vector<TranslationProfile>& profiles = {});

const TranslationProfile* findBestEnabledProfileByKind(
    const std::vector<TranslationProfile>& profiles,
    std::string_view kind) noexcept;

} // namespace tools3000::core::translate::internal

#endif // TOOLS3000_CORE_TRANSLATE_TRANSLATIONINTERNAL_H
