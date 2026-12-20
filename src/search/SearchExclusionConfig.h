#ifndef TOOLS3000_SEARCH_SEARCH_EXCLUSION_CONFIG_H
#define TOOLS3000_SEARCH_SEARCH_EXCLUSION_CONFIG_H

#include "common/search_protocol/SearchRequestLimits.h"
#include "core/config/ConfigManager.h"

#include <algorithm>
#include <cctype>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>
#include <nlohmann/json.hpp>

namespace tools3000::search {

inline std::vector<std::string> normalizeFormatListJson(const nlohmann::json& raw) {
    std::vector<std::string> out;
    const auto pushClean = [&](std::string_view token) {
        while (!token.empty() && (token.front() == ' ' || token.front() == '\t' || token.front() == '.')) {
            token.remove_prefix(1);
        }
        while (!token.empty() && (token.back() == ' ' || token.back() == '\t')) {
            token.remove_suffix(1);
        }
        if (token.empty() || token.size() > tools3000::service::search_limits::MaxFormatUtf8Bytes) {
            return;
        }
        std::string lower(token);
        std::transform(lower.begin(), lower.end(), lower.begin(),
                       [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        if (std::find(out.begin(), out.end(), lower) == out.end() &&
            out.size() < tools3000::service::search_limits::MaxFormatItems) {
            out.push_back(std::move(lower));
        }
    };

    if (raw.is_array()) {
        for (const auto& item : raw) {
            if (item.is_string()) {
                pushClean(item.get_ref<const std::string&>());
            }
        }
    } else if (raw.is_string()) {
        const auto& text = raw.get_ref<const std::string&>();
        std::size_t start = 0;
        while (start <= text.size()) {
            std::size_t comma = text.find_first_of(",;", start);
            if (comma == std::string::npos) {
                pushClean(std::string_view(text).substr(start));
                break;
            }
            pushClean(std::string_view(text).substr(start, comma - start));
            start = comma + 1;
        }
    }
    return out;
}

inline std::vector<std::string> normalizeExcludedPathListJson(const nlohmann::json& raw) {
    std::vector<std::string> out;
    std::unordered_set<std::string> seenLower;

    const auto pushClean = [&](std::string_view token) {
        while (!token.empty() &&
               (token.front() == ' ' || token.front() == '\t' || token.front() == '\r' || token.front() == '\n')) {
            token.remove_prefix(1);
        }
        while (!token.empty() &&
               (token.back() == ' ' || token.back() == '\t' || token.back() == '\r' || token.back() == '\n')) {
            token.remove_suffix(1);
        }
        if (token.size() >= 2 && token.front() == '"' && token.back() == '"') {
            token.remove_prefix(1);
            token.remove_suffix(1);
        }
        if (token.empty() || token.size() > tools3000::service::search_limits::MaxExcludeUtf8Bytes) {
            return;
        }
        std::string cleaned(token);
        std::replace(cleaned.begin(), cleaned.end(), '/', '\\');
        while (cleaned.size() > 3 && cleaned.back() == '\\') {
            cleaned.pop_back();
        }
        if (cleaned.empty()) return;
        std::string key = cleaned;
        std::transform(key.begin(), key.end(), key.begin(),
                       [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        if (seenLower.insert(key).second &&
            out.size() < tools3000::service::search_limits::MaxExcludeItems) {
            out.push_back(std::move(cleaned));
        }
    };

    if (raw.is_array()) {
        for (const auto& item : raw) {
            if (item.is_string()) {
                pushClean(item.get_ref<const std::string&>());
            }
        }
    } else if (raw.is_string()) {
        const auto& text = raw.get_ref<const std::string&>();
        std::size_t start = 0;
        while (start <= text.size()) {
            const std::size_t sep = text.find_first_of(";\r\n", start);
            if (sep == std::string::npos) {
                pushClean(std::string_view(text).substr(start));
                break;
            }
            pushClean(std::string_view(text).substr(start, sep - start));
            start = sep + 1;
        }
    }
    return out;
}

inline std::string normalizeSingleExcludedFilePattern(std::string_view token) {
    while (!token.empty() &&
           (token.front() == ' ' || token.front() == '\t' || token.front() == '\r' || token.front() == '\n')) {
        token.remove_prefix(1);
    }
    while (!token.empty() &&
           (token.back() == ' ' || token.back() == '\t' || token.back() == '\r' || token.back() == '\n')) {
        token.remove_suffix(1);
    }
    if (token.size() >= 2 && token.front() == '"' && token.back() == '"') {
        token.remove_prefix(1);
        token.remove_suffix(1);
    }
    if (token.empty() || token.size() > 128) {
        return {};
    }
    if (token.find('/') != std::string_view::npos || token.find('\\') != std::string_view::npos) {
        return {};
    }
    if (token.size() > 5) {
        std::string head(token.substr(0, 5));
        std::transform(head.begin(), head.end(), head.begin(),
                       [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        if (head == "file:") {
            token.remove_prefix(5);
            while (!token.empty() && (token.front() == ' ' || token.front() == '\t')) token.remove_prefix(1);
        }
    }
    if (token.empty()) return {};

    std::string cleaned(token);
    const bool hasWildcard = cleaned.find('*') != std::string::npos || cleaned.find('?') != std::string::npos;
    if (!hasWildcard) {
        const size_t dotPos = cleaned.find('.');
        if (dotPos == std::string::npos) {
            std::transform(cleaned.begin(), cleaned.end(), cleaned.begin(),
                           [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
            return "*." + cleaned;
        }
        if (dotPos == 0 && cleaned.size() > 1 && cleaned.find('.', 1) == std::string::npos) {
            std::string tail = cleaned.substr(1);
            std::string lowTail = tail;
            std::transform(lowTail.begin(), lowTail.end(), lowTail.begin(),
                           [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
            const bool allAlnum = !tail.empty() && tail.size() <= 8 &&
                                  std::all_of(tail.begin(), tail.end(),
                                              [](unsigned char c) { return std::isalnum(c) != 0; });
            if (allAlnum && lowTail != "gitignore" && lowTail != "env") {
                return "*." + lowTail;
            }
        }
        return cleaned;
    }
    if (cleaned.size() >= 3 && cleaned[0] == '*' && cleaned[1] == '.' &&
        cleaned.find('*', 2) == std::string::npos && cleaned.find('?', 2) == std::string::npos) {
        std::transform(cleaned.begin() + 2, cleaned.end(), cleaned.begin() + 2,
                       [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
    }
    return cleaned;
}

inline std::vector<std::string> normalizeExcludedFilePatternListJson(const nlohmann::json& raw) {
    std::vector<std::string> out;
    std::unordered_set<std::string> seenLower;

    const auto pushToken = [&](std::string_view token) {
        std::string norm = normalizeSingleExcludedFilePattern(token);
        if (norm.empty()) return;
        std::string key = norm;
        std::transform(key.begin(), key.end(), key.begin(),
                       [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        if (seenLower.insert(key).second && out.size() < 64u) {
            out.push_back(std::move(norm));
        }
    };

    const auto splitAndPush = [&](std::string_view text) {
        std::size_t start = 0;
        while (start <= text.size()) {
            const std::size_t sep = text.find_first_of(",;\r\n \t", start);
            if (sep == std::string_view::npos) {
                pushToken(text.substr(start));
                break;
            }
            pushToken(text.substr(start, sep - start));
            start = sep + 1;
        }
    };

    if (raw.is_array()) {
        for (const auto& item : raw) {
            if (item.is_string()) {
                splitAndPush(item.get_ref<const std::string&>());
            }
        }
    } else if (raw.is_string()) {
        splitAndPush(raw.get_ref<const std::string&>());
    }
    return out;
}

inline std::string encodeFileExclusionRuleForMatcher(const std::string& rule) {
    if (rule.empty()) return {};
    const bool hasWildcard = rule.find('*') != std::string::npos || rule.find('?') != std::string::npos;
    if (hasWildcard) return rule;
    if (rule.size() > 5) {
        std::string head = rule.substr(0, 5);
        std::transform(head.begin(), head.end(), head.begin(),
                       [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
        if (head == "file:") return rule;
    }
    return "file:" + rule;
}

inline std::vector<std::string> getCustomExcludedFilePatternsFromConfig() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    auto patterns = normalizeExcludedFilePatternListJson(
        cfg.get<nlohmann::json>("/search/customExcludedFilePatterns", nlohmann::json::array()));
    if (patterns.empty()) {
        const auto uiPrefs = cfg.get<nlohmann::json>("/search/uiPreferences", nlohmann::json::object());
        if (uiPrefs.is_object() && uiPrefs.contains("customExcludedFilePatterns")) {
            patterns = normalizeExcludedFilePatternListJson(uiPrefs["customExcludedFilePatterns"]);
        }
    }
    return patterns;
}

inline std::vector<std::string> getCustomExcludedPathsFromConfig() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    auto paths = normalizeExcludedPathListJson(
        cfg.get<nlohmann::json>("/search/customExcludedPaths", nlohmann::json::array()));
    if (paths.empty()) {
        const auto uiPrefs = cfg.get<nlohmann::json>("/search/uiPreferences", nlohmann::json::object());
        if (uiPrefs.is_object() && uiPrefs.contains("customExcludedPaths")) {
            paths = normalizeExcludedPathListJson(uiPrefs["customExcludedPaths"]);
        }
    }
    return paths;
}

} // namespace tools3000::search

#endif // TOOLS3000_SEARCH_SEARCH_EXCLUSION_CONFIG_H
