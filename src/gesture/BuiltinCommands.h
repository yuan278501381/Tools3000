#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// BuiltinCommandDispatcher — 手势模块兼容代理层
//
// 核心实现已下沉至 Tools3000Core.dll (core/commands/BuiltinCommandBus.h)，
// 本类保持原有 API 100% 兼容并全部透明转发至全局单一事实源 BuiltinCommandBus。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_GESTURE_BUILTINCOMMANDS_H
#define TOOLS3000_GESTURE_BUILTINCOMMANDS_H

#include "gesture/GestureAction.h"

#include <functional>
#include <string>
#include <string_view>

namespace tools3000::gesture {

/// RFC 3986 标准 UTF-8 百分号编码与安全网页搜索 URL 构造（直接复用 Tools3000Core 同一符号，杜绝跨命名空间二义性）
using tools3000::core::urlEncodeUtf8;
using tools3000::core::buildWebSearchUrl;

class BuiltinCommandDispatcher {
public:
    using Handler = tools3000::core::BuiltinCommandBus::Handler;
    using ParamHandler = tools3000::core::BuiltinCommandBus::ParamHandler;

    static BuiltinCommandDispatcher& instance();

    /// 注册应用级命令的无参回调（写入全局 BuiltinCommandBus）
    void registerHandler(BuiltinCommand cmd, Handler handler);

    /// 注册支持附加字符串参数的应用级命令回调（写入全局 BuiltinCommandBus）
    void registerParamHandler(BuiltinCommand cmd, ParamHandler handler);

    /// 精准注销单条命令回调（插件停用时仅注销自有命令，严禁误删宿主或其他模块 Handler）
    void unregisterHandler(BuiltinCommand cmd);

    /// 清理所有应用级命令回调（仅限测试隔离或进程退出）
    void clearHandlers();

    /// 执行一条内置命令（转发至全局 BuiltinCommandBus，鼠标手势优先模式）
    void execute(BuiltinCommand cmd, void* targetWindow = nullptr, const std::string& param = {}) const;

    /// 查询是否已注册特定命令的 Handler 回调
    bool hasHandler(BuiltinCommand cmd) const;

private:
    BuiltinCommandDispatcher() = default;
    BuiltinCommandDispatcher(const BuiltinCommandDispatcher&) = delete;
    BuiltinCommandDispatcher& operator=(const BuiltinCommandDispatcher&) = delete;
};

}  // namespace tools3000::gesture

#endif  // TOOLS3000_GESTURE_BUILTINCOMMANDS_H
