// ─────────────────────────────────────────────────────────────────────────────
// HostRuntimeState.cpp — 宿主共享运行时状态单例与 JSON/字符串纯辅助实现
// ─────────────────────────────────────────────────────────────────────────────

#include "host/HostRuntimeState.h"

#include <cctype>

namespace tools3000::host {

HostRuntimeState& HostRuntimeState::instance() {
    static HostRuntimeState s_instance;
    return s_instance;
}

std::string jsonStringOr(const nlohmann::json& obj, const char* key, std::string fallback) {
    if (!obj.is_object()) return fallback;
    const auto it = obj.find(key);
    if (it == obj.end() || !it->is_string()) return fallback;
    return it->get<std::string>();
}

int jsonIntOr(const nlohmann::json& obj, const char* key, int fallback) {
    if (!obj.is_object()) return fallback;
    const auto it = obj.find(key);
    if (it == obj.end() || !it->is_number()) return fallback;
    return it->get<int>();
}

bool jsonBoolOr(const nlohmann::json& obj, const char* key, bool fallback) {
    if (!obj.is_object()) return fallback;
    const auto it = obj.find(key);
    if (it == obj.end() || !it->is_boolean()) return fallback;
    return it->get<bool>();
}

std::string trimAsciiWhitespace(std::string_view s) {
    size_t start = 0;
    while (start < s.size() && std::isspace(static_cast<unsigned char>(s[start]))) {
        ++start;
    }
    size_t end = s.size();
    while (end > start && std::isspace(static_cast<unsigned char>(s[end - 1]))) {
        --end;
    }
    return std::string(s.substr(start, end - start));
}

bool isTranslateInPlacePresetId(std::string_view id) noexcept {
    return id == "preset.translate_replace" || id == "preset.translate_inplace";
}

}  // namespace tools3000::host
