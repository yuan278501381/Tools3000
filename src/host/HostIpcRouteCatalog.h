#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HostIpcRouteCatalog.h — 宿主 MessageBridge 按域注册路由清单单一事实源 (SSOT)
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_HOST_HOSTIPCROUTECATALOG_H
#define TOOLS3000_HOST_HOSTIPCROUTECATALOG_H

#include <cstddef>
#include <cstdint>
#include <string_view>
#include <vector>

namespace tools3000::host {

enum class HostIpcDomain : uint8_t {
    System = 0,
    QuickLookSearch = 1,
    InputOverlay = 2,
    PostPlugin = 3,
};

struct HostIpcRouteEntry {
    std::string_view method;
    HostIpcDomain domain;
    bool isAsync;
    bool isRaw;
};

class HostIpcRouteCatalog {
public:
    static const std::vector<HostIpcRouteEntry>& allRoutes();
    static std::vector<std::string_view> methodsForDomain(HostIpcDomain domain);
    static bool contains(std::string_view method) noexcept;
    static size_t count() noexcept;
};

}  // namespace tools3000::host

#endif  // TOOLS3000_HOST_HOSTIPCROUTECATALOG_H
