#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// PluginTranslateBridge.h — 截图插件 IPC 中的翻译配置序列化、校验与连通性测试桥接
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_PLUGINTRANSLATEBRIDGE_H
#define TOOLS3000_CAPTURE_PLUGINTRANSLATEBRIDGE_H

#include "core/translate/TranslationTypes.h"

#include <string>
#include <nlohmann/json.hpp>

namespace tools3000::capture::translate_bridge {

/// 将内部翻译通道标识映射为前端 UI 设置协议字符串
std::string providerToUi(const std::string& provider);

/// 序列化翻译设置供 UI 设置页读取（所有 API Key / AppID 严格脱敏）
nlohmann::json serializeTranslateSettings(
    const tools3000::core::translate::TranslationSettings& settings);

/// 校验并将前端提交的翻译设置补丁合并到目标 TranslationSettings
bool applyTranslateParams(
    tools3000::core::translate::TranslationSettings& dst,
    const nlohmann::json& params,
    std::string& outError);

/// 处理 translate.testConnection IPC 请求（支持针对未保存槽位草稿与指定 profileId 测试）
nlohmann::json handleTestConnection(const nlohmann::json& params);

} // namespace tools3000::capture::translate_bridge

#endif // TOOLS3000_CAPTURE_PLUGINTRANSLATEBRIDGE_H
