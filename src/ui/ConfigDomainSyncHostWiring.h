#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ConfigDomainSyncHostWiring.h — 宿主消息窗口与 ConfigDomainSyncBridge 接线助手
//
// 职责:
//   - 将 80ms Win32 定时器防抖、GPUI 连接态零唤醒检查与 MessageBridge 脏域事件推送
//     绑定到主进程消息窗口，避免 src/main.cpp 行数膨胀。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_CONFIGDOMAINSYNCHOSTWIRING_H
#define TOOLS3000_UI_CONFIGDOMAINSYNCHOSTWIRING_H

#include "core/config/ConfigDomainSyncBridge.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/ipc/MessageBridge.h"
#include "ui/NativeUiHostClient.h"

#include <windows.h>

#include <string>
#include <vector>

namespace tools3000::ui {

inline constexpr UINT kConfigDomainSyncDebounceMs = 80;

inline void startHostConfigDomainSyncBridge(HWND hwnd, UINT_PTR timerId) {
    tools3000::core::ConfigDomainSyncBridge::instance().start(
        [hwnd, timerId]() {
            tools3000::core::MainThreadDispatcher::instance().postDeferred([hwnd, timerId]() {
                if (hwnd && IsWindow(hwnd)) {
                    SetTimer(hwnd, timerId, kConfigDomainSyncDebounceMs, nullptr);
                }
            });
        },
        []() {
            return NativeUiHostClient::gpuiInstance().isConnected();
        },
        [](const std::vector<std::string>& domains) {
            tools3000::core::MessageBridge::instance().pushEvent(
                "settings:domainsInvalidated", {{"domains", domains}});
        });
}

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_CONFIGDOMAINSYNCHOSTWIRING_H
