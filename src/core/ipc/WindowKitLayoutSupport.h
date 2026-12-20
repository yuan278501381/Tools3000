#pragma once

#include <nlohmann/json.hpp>

#include <string>

namespace tools3000::core::wk_detail {

/// 将旧版内置模板 ID 映射为当前 template_* 稳定 ID
std::string mapLegacyBuiltinLayoutId(const std::string& id);

/// 构造 6 大默认内置分屏布局模板（含 2x2 四宫格 Grid）
nlohmann::json buildBuiltinZoneLayouts();

}  // namespace tools3000::core::wk_detail
