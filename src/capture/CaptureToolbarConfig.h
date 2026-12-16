#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureToolbarConfig.h — 截图主工具栏自定义排序与显隐配置单一事实源 (SSOT)
//
// 职责:
//   1. 声明 20 项可定制主工具栏按钮 ID 与 4 组逻辑分组归属（用于智能自动生成竖线分隔符）
//   2. 永久锁定 cancel / confirm 在最右端且不可隐藏
//   3. 提供纯函数归一化算法（去重、过滤非法项、自动补齐版本新增工具）与 ConfigManager 读写接口
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTURE_TOOLBAR_CONFIG_H
#define TOOLS3000_CAPTURE_CAPTURE_TOOLBAR_CONFIG_H

#include "core/config/ConfigManager.h"

#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::capture {

inline constexpr const char* kCaptureToolbarOrderConfigKey = "/capture/toolbarOrder";
inline constexpr const char* kCaptureToolbarHiddenConfigKey = "/capture/toolbarHidden";

/// 权威 20 项可定制截图主工具栏工具 ID 默认顺序（必须与设置中心 UI 100% 逐字符一致）
inline const std::vector<std::string>& defaultCaptureToolbarOrder() {
    static const std::vector<std::string> kDefaultOrder = {
        "shape", "pen", "arrow", "text", "number", "magnifier", "mosaic", "inpaint", "eraser",
        "undo", "redo",
        "ocr", "translate", "qrcode", "pin", "scroll", "record", "beauty",
        "copy", "save"
    };
    return kDefaultOrder;
}

/// 返回可定制工具 ID 的逻辑分组索引（0=标注工具, 1=历史操作, 2=增强能力, 3=输出交付；未知或永久锁定项返回 -1）
inline int captureToolbarToolGroup(std::string_view id) noexcept {
    // 组 0：标注工具
    if (id == "shape" || id == "pen" || id == "arrow" || id == "text" ||
        id == "number" || id == "magnifier" || id == "mosaic" ||
        id == "inpaint" || id == "eraser") {
        return 0;
    }
    // 组 1：历史操作
    if (id == "undo" || id == "redo") {
        return 1;
    }
    // 组 2：增强能力
    if (id == "ocr" || id == "translate" || id == "qrcode" || id == "pin" ||
        id == "scroll" || id == "record" || id == "beauty") {
        return 2;
    }
    // 组 3：输出交付
    if (id == "copy" || id == "save") {
        return 3;
    }
    return -1;
}

/// 判断给定 ID 是否属于 20 项可定制工具集合（cancel / confirm 及未知值均返回 false）
inline bool isCustomizableCaptureToolbarToolId(std::string_view id) noexcept {
    return captureToolbarToolGroup(id) >= 0;
}

/// 归一化工具栏顺序：去重、过滤未知 ID 与锁定项，并将遗漏的新增工具按默认相对顺序补齐至末尾
inline std::vector<std::string> normalizeCaptureToolbarOrder(const std::vector<std::string>& raw) {
    const auto& defaults = defaultCaptureToolbarOrder();
    std::vector<std::string> result;
    result.reserve(defaults.size());
    std::unordered_set<std::string> seen;
    seen.reserve(defaults.size() * 2);

    for (const auto& id : raw) {
        if (!isCustomizableCaptureToolbarToolId(id)) {
            continue;
        }
        if (seen.insert(id).second) {
            result.push_back(id);
        }
    }
    for (const auto& id : defaults) {
        if (seen.insert(id).second) {
            result.push_back(id);
        }
    }
    return result;
}

/// 归一化工具栏隐藏列表：去重、仅保留 20 项可定制集合内的合法 ID（自动忽略 cancel / confirm 与非法值）
inline std::vector<std::string> normalizeCaptureToolbarHidden(const std::vector<std::string>& raw) {
    std::vector<std::string> result;
    result.reserve(raw.size());
    std::unordered_set<std::string> seen;
    seen.reserve(raw.size() * 2 + 4);

    for (const auto& id : raw) {
        if (!isCustomizableCaptureToolbarToolId(id)) {
            continue;
        }
        if (seen.insert(id).second) {
            result.push_back(id);
        }
    }
    return result;
}

inline std::vector<std::string> readCaptureToolbarStringArray(const char* configKey) {
    std::vector<std::string> raw;
    const auto arr = tools3000::core::ConfigManager::instance().get<nlohmann::json>(
        configKey, nlohmann::json::array());
    if (arr.is_array()) {
        raw.reserve(arr.size());
        for (const auto& item : arr) {
            if (item.is_string()) {
                raw.push_back(item.get<std::string>());
            }
        }
    }
    return raw;
}

inline std::vector<std::string> loadCaptureToolbarOrderFromConfig() {
    return normalizeCaptureToolbarOrder(readCaptureToolbarStringArray(kCaptureToolbarOrderConfigKey));
}

inline std::vector<std::string> loadCaptureToolbarHiddenFromConfig() {
    return normalizeCaptureToolbarHidden(readCaptureToolbarStringArray(kCaptureToolbarHiddenConfigKey));
}

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_CAPTURE_TOOLBAR_CONFIG_H
