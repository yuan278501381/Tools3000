#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// MicroGuideState.h — 通用上下文微引导状态单一事实源 (SSOT)
//
// 职责:
//   - 统一读写持久化配置节点 `/onboarding/microGuides/<tipId>`；
//   - 字段模型: { "dismissed": bool, "useCount": int, "graduated": bool }；
//   - 达到默认毕业阈值 (useCount >= 3) 后静默自动毕业，支持用户主动关闭、
//     设置页显式掌握毕业以及重置全部微引导状态；
//   - 零业务耦合、零静态跨 DLL 可变状态，严格依托 ConfigManager 单例工作。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_CONFIG_MICROGUIDESTATE_H
#define TOOLS3000_CORE_CONFIG_MICROGUIDESTATE_H

#include "core/config/ConfigManager.h"

#include <nlohmann/json.hpp>

#include <algorithm>
#include <cctype>
#include <string>
#include <string_view>

namespace tools3000::core {

struct MicroGuideRecord {
    bool dismissed = false;
    int useCount = 0;
    bool graduated = false;
};

class MicroGuideState {
public:
    static constexpr int kDefaultGraduateUseCount = 3;
    static constexpr const char* kConfigRootPrefix = "/onboarding/microGuides";

    [[nodiscard]] static bool isValidTipId(std::string_view tipId) noexcept {
        if (tipId.empty() || tipId.size() > 64) {
            return false;
        }
        for (const unsigned char ch : tipId) {
            const bool ok = (std::isalnum(ch) != 0) || ch == '_' || ch == '-' || ch == '.';
            if (!ok) {
                return false;
            }
        }
        return true;
    }

    [[nodiscard]] static std::string configPathFor(std::string_view tipId) {
        if (!isValidTipId(tipId)) {
            return {};
        }
        std::string path(kConfigRootPrefix);
        path.push_back('/');
        path.append(tipId);
        return path;
    }

    [[nodiscard]] static MicroGuideRecord readRecord(std::string_view tipId) {
        MicroGuideRecord rec{};
        const std::string path = configPathFor(tipId);
        if (path.empty()) {
            return rec;
        }
        const auto raw = ConfigManager::instance().get<nlohmann::json>(path, nlohmann::json::object());
        if (!raw.is_object()) {
            return rec;
        }
        rec.dismissed = raw.value("dismissed", false);
        rec.useCount = (std::max)(0, raw.value("useCount", 0));
        rec.graduated = raw.value("graduated", false);
        return rec;
    }

    [[nodiscard]] static bool shouldShow(
        std::string_view tipId,
        int graduateThreshold = kDefaultGraduateUseCount) {
        if (!isValidTipId(tipId)) {
            return false;
        }
        const int threshold = (std::max)(1, graduateThreshold);
        const MicroGuideRecord rec = readRecord(tipId);
        return !rec.dismissed && !rec.graduated && rec.useCount < threshold;
    }

    static bool markDismissed(std::string_view tipId) {
        const std::string path = configPathFor(tipId);
        if (path.empty()) {
            return false;
        }
        MicroGuideRecord rec = readRecord(tipId);
        rec.dismissed = true;
        return writeRecord(path, rec);
    }

    static bool markGraduated(std::string_view tipId) {
        const std::string path = configPathFor(tipId);
        if (path.empty()) {
            return false;
        }
        MicroGuideRecord rec = readRecord(tipId);
        rec.graduated = true;
        return writeRecord(path, rec);
    }

    static MicroGuideRecord recordUse(
        std::string_view tipId,
        int graduateThreshold = kDefaultGraduateUseCount) {
        MicroGuideRecord rec = readRecord(tipId);
        const std::string path = configPathFor(tipId);
        if (path.empty()) {
            return rec;
        }
        const int threshold = (std::max)(1, graduateThreshold);
        if (rec.useCount < 1000000) {
            ++rec.useCount;
        }
        if (rec.useCount >= threshold) {
            rec.graduated = true;
        }
        (void)writeRecord(path, rec);
        return rec;
    }

    static bool resetTip(std::string_view tipId) {
        const std::string path = configPathFor(tipId);
        if (path.empty()) {
            return false;
        }
        return ConfigManager::instance().remove(path);
    }

    static bool resetAll() {
        return ConfigManager::instance().remove(kConfigRootPrefix);
    }

private:
    static bool writeRecord(const std::string& path, const MicroGuideRecord& rec) {
        nlohmann::json obj = {
            {"dismissed", rec.dismissed},
            {"useCount", rec.useCount},
            {"graduated", rec.graduated},
        };
        return ConfigManager::instance().set<nlohmann::json>(path, obj);
    }
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_CONFIG_MICROGUIDESTATE_H
