// ─────────────────────────────────────────────────────────────────────────────
// BuiltinCommands.cpp — 手势模块内置命令透明转发层 (指向 Tools3000Core::BuiltinCommandBus)
// ─────────────────────────────────────────────────────────────────────────────

#include "gesture/BuiltinCommands.h"

namespace tools3000::gesture {

BuiltinCommandDispatcher& BuiltinCommandDispatcher::instance() {
    static BuiltinCommandDispatcher inst;
    return inst;
}

void BuiltinCommandDispatcher::registerHandler(BuiltinCommand cmd, Handler handler) {
    tools3000::core::BuiltinCommandBus::instance().registerHandler(cmd, std::move(handler));
}

void BuiltinCommandDispatcher::registerParamHandler(BuiltinCommand cmd, ParamHandler handler) {
    tools3000::core::BuiltinCommandBus::instance().registerParamHandler(cmd, std::move(handler));
}

void BuiltinCommandDispatcher::unregisterHandler(BuiltinCommand cmd) {
    tools3000::core::BuiltinCommandBus::instance().unregisterHandler(cmd);
}

void BuiltinCommandDispatcher::clearHandlers() {
    tools3000::core::BuiltinCommandBus::instance().clearHandlers();
}

bool BuiltinCommandDispatcher::hasHandler(BuiltinCommand cmd) const {
    return tools3000::core::BuiltinCommandBus::instance().hasHandler(cmd);
}

void BuiltinCommandDispatcher::execute(BuiltinCommand cmd, void* targetWindowPtr, const std::string& param) const {
    tools3000::core::CommandExecutionContext ctx;
    ctx.targetWindow = targetWindowPtr;
    ctx.param = param;
    ctx.preferForegroundWindow = false;
    tools3000::core::BuiltinCommandBus::instance().execute(cmd, ctx);
}

}  // namespace tools3000::gesture
