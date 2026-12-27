// ─────────────────────────────────────────────────────────────────────────────
// HostIpcRouter.cpp — 宿主 IPC 路由注册完整性核验实现
// ─────────────────────────────────────────────────────────────────────────────

#include "host/HostIpcRouter.h"

#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "host/HostIpcRouteCatalog.h"

namespace tools3000::host {

void HostIpcRouter::verifyRegisteredHostRoutes() {
    auto& bridge = tools3000::core::MessageBridge::instance();
    size_t missingCount = 0;
    for (const auto& entry : HostIpcRouteCatalog::allRoutes()) {
        if (!bridge.hasHandler(std::string(entry.method))) {
            ++missingCount;
            LOG_WARN("HostIpcRouter: missing host route '{}'", entry.method);
        }
    }
    if (missingCount > 0) {
        LOG_WARN("HostIpcRouter: {} catalog route(s) not registered", missingCount);
    }
}

}  // namespace tools3000::host
