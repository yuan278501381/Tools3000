#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureToolbarConfig.h — 截图主工具栏自定义排序与显隐配置单一事实源 (SSOT)
//
// 职责:
//   1. 声明 23 项可定制主工具栏按钮 ID 与 4 组逻辑分组归属（矩形/椭圆/直线/聚光灯全提一级）
//   2. 固定最右侧的更多工具、取消和完成
//   3. 提供纯函数归一化算法（自动将历史 "shape" 无损展开为 rect/ellipse/line，自动补齐新增工具）
//   4. 为截图现场自定义面板提供三档预设、重排与显隐切换
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTURE_TOOLBAR_CONFIG_H
#define TOOLS3000_CAPTURE_CAPTURE_TOOLBAR_CONFIG_H

#include "core/config/ConfigManager.h"

#include <algorithm>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::capture {

inline constexpr const char* kCaptureToolbarOrderConfigKey = "/capture/toolbarOrder";
inline constexpr const char* kCaptureToolbarHiddenConfigKey = "/capture/toolbarHidden";

/// 工具栏一键布局预设枚举（全显 / 标准精选 / 极简快截）
enum class CaptureToolbarPreset : int {
    Full = 0,
    Standard = 1,
    Minimal = 2,
};

/// 23 项可定制工具的默认顺序。只有显式重置才覆盖用户排序。
inline const std::vector<std::string>& defaultCaptureToolbarOrder() {
    static const std::vector<std::string> kDefaultOrder = {
        "rect", "ellipse", "line", "pen", "arrow", "text", "number",
        "magnifier", "mosaic", "spotlight", "inpaint", "eraser",
        "undo", "redo",
        "ocr", "translate", "qrcode", "pin", "scroll", "record", "beauty",
        "copy", "save"
    };
    return kDefaultOrder;
}

/// 返回可定制工具 ID 的逻辑分组索引（0=标注工具, 1=历史操作, 2=增强能力, 3=输出交付；未知或永久锁定项返回 -1）
inline int captureToolbarToolGroup(std::string_view id) noexcept {
    // 组 0：标注工具（矩形/椭圆/直线/聚光灯全为独立一级工具）
    if (id == "rect" || id == "ellipse" || id == "line" ||
        id == "pen" || id == "arrow" || id == "text" ||
        id == "number" || id == "magnifier" || id == "mosaic" ||
        id == "spotlight" || id == "inpaint" || id == "eraser") {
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

/// 判断给定 ID 是否属于 23 项可定制工具集合（customize / cancel / confirm 及未知值均返回 false）
inline bool isCustomizableCaptureToolbarToolId(std::string_view id) noexcept {
    return captureToolbarToolGroup(id) >= 0;
}

/// 归一化工具栏顺序：兼容展开历史 "shape" -> rect/ellipse/line，去重过滤非法/锁定项，并按默认相对顺序补齐遗漏项
inline std::vector<std::string> normalizeCaptureToolbarOrder(const std::vector<std::string>& raw) {
    const auto& defaults = defaultCaptureToolbarOrder();
    std::vector<std::string> result;
    result.reserve(defaults.size());
    std::unordered_set<std::string> seen;
    seen.reserve(defaults.size() * 2);

    auto pushIfNew = [&](const std::string& id) {
        if (!isCustomizableCaptureToolbarToolId(id)) {
            return;
        }
        if (seen.insert(id).second) {
            result.push_back(id);
        }
    };

    for (const auto& id : raw) {
        if (id == "shape") {
            // 历史版本折叠的 "shape" 原地无损展开为独立一级矩形/椭圆/直线
            pushIfNew("rect");
            pushIfNew("ellipse");
            pushIfNew("line");
            continue;
        }
        pushIfNew(id);
    }
    for (const auto& id : defaults) {
        pushIfNew(id);
    }
    return result;
}

/// 归一化工具栏隐藏列表：兼容展开历史 "shape" -> rect/ellipse/line/spotlight，去重且永久忽略锁定项
inline std::vector<std::string> normalizeCaptureToolbarHidden(const std::vector<std::string>& raw) {
    std::vector<std::string> result;
    result.reserve(raw.size() + 4);
    std::unordered_set<std::string> seen;
    seen.reserve(raw.size() * 2 + 8);

    auto pushIfNew = [&](const std::string& id) {
        if (!isCustomizableCaptureToolbarToolId(id)) {
            return;
        }
        if (seen.insert(id).second) {
            result.push_back(id);
        }
    };

    for (const auto& id : raw) {
        if (id == "shape") {
            pushIfNew("rect");
            pushIfNew("ellipse");
            pushIfNew("line");
            pushIfNew("spotlight");
            continue;
        }
        pushIfNew(id);
    }
    return result;
}

/// 返回指定预设对应的隐藏工具 ID 列表
inline std::vector<std::string> captureToolbarHiddenForPreset(CaptureToolbarPreset preset) {
    switch (preset) {
        case CaptureToolbarPreset::Standard:
            return normalizeCaptureToolbarHidden({
                "spotlight", "magnifier", "inpaint", "eraser", "qrcode", "scroll", "record", "beauty"
            });
        case CaptureToolbarPreset::Minimal:
            return normalizeCaptureToolbarHidden({
                "pen", "number", "magnifier", "spotlight", "inpaint", "eraser",
                "redo", "translate", "qrcode", "scroll", "record", "beauty"
            });
        case CaptureToolbarPreset::Full:
        default:
            return {};
    }
}

/// 纯函数重排：将 fromId 移动至归一化顺序中的 targetIndex 位置
inline std::vector<std::string> reorderCaptureToolbarOrder(
    const std::vector<std::string>& currentOrder,
    std::string_view fromId,
    int targetIndex) {
    std::vector<std::string> order = normalizeCaptureToolbarOrder(currentOrder);
    if (!isCustomizableCaptureToolbarToolId(fromId) || order.empty()) {
        return order;
    }
    auto it = std::find(order.begin(), order.end(), fromId);
    if (it == order.end()) {
        return order;
    }
    const std::string moved = *it;
    order.erase(it);
    const int clamped = std::clamp(targetIndex, 0, static_cast<int>(order.size()));
    order.insert(order.begin() + clamped, moved);
    return order;
}

/// 纯函数切换单个工具的显隐状态（返回归一化后的新隐藏列表，outNowHidden 告知切换后是否处于隐藏态）
inline std::vector<std::string> toggleCaptureToolbarHidden(
    const std::vector<std::string>& currentHidden,
    std::string_view toolId,
    bool* outNowHidden = nullptr) {
    std::vector<std::string> hidden = normalizeCaptureToolbarHidden(currentHidden);
    if (!isCustomizableCaptureToolbarToolId(toolId)) {
        if (outNowHidden) *outNowHidden = false;
        return hidden;
    }
    auto it = std::find(hidden.begin(), hidden.end(), toolId);
    if (it != hidden.end()) {
        hidden.erase(it);
        if (outNowHidden) *outNowHidden = false;
    } else {
        hidden.emplace_back(toolId);
        if (outNowHidden) *outNowHidden = true;
    }
    return normalizeCaptureToolbarHidden(hidden);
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
    const auto& config = core::ConfigManager::instance();
    // An explicit empty array means "show all"; do not change earlier custom layouts.
    if (!config.has(kCaptureToolbarHiddenConfigKey) && !config.has(kCaptureToolbarOrderConfigKey))
        return captureToolbarHiddenForPreset(CaptureToolbarPreset::Standard);
    return normalizeCaptureToolbarHidden(readCaptureToolbarStringArray(kCaptureToolbarHiddenConfigKey));
}

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_CAPTURE_TOOLBAR_CONFIG_H
