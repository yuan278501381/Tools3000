#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HostIpcRouter.h — 按功能域拆分的高内聚宿主 IPC 路由注册接口
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_HOST_HOSTIPCROUTER_H
#define TOOLS3000_HOST_HOSTIPCROUTER_H

#include <windows.h>

#include <functional>

namespace tools3000::host {

struct HostIpcSystemRoutes {
    static void registerWorkflowAndCoreSystemRoutes();
    static void registerDiagnosticsAndAppRoutes(HWND hwnd);
    static void registerPostPluginRoutes();
};

struct HostIpcQuickLookSearchRoutes {
    static void registerSearchRoutes(std::function<void()> toggleSearchSafe);
    static void registerTodoAndQuickLookRoutes();
};

struct HostIpcInputOverlayRoutes {
    static void registerSpotlightRoutes();
    static void registerScreenAnnotatorRoutes();
    static void registerRemoteRoutes();
    static void registerClipboardRoutes(
        std::function<void()> registerClipboardHotkey,
        std::function<void()> syncPasteQueueOverlayConfig);
    static void registerTextExpanderRoutes();
    static void registerKeyboardAndMouseRemapperRoutes();
    static void registerWindowManagerRoutes();
    static void registerRemoteTailRoutes();
};

struct HostIpcRouter {
    static void verifyRegisteredHostRoutes();
};

}  // namespace tools3000::host

#endif  // TOOLS3000_HOST_HOSTIPCROUTER_H
