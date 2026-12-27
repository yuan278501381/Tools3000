#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HostSubsystemLifecycle.h — 宿主子系统分段初始化与逆序安全停机编排器
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_HOST_HOSTSUBSYSTEMLIFECYCLE_H
#define TOOLS3000_HOST_HOSTSUBSYSTEMLIFECYCLE_H

#include <windows.h>

namespace tools3000::host {

void initializeSubsystems(HWND hwnd);
void shutdownSubsystems();

}  // namespace tools3000::host

#endif  // TOOLS3000_HOST_HOSTSUBSYSTEMLIFECYCLE_H
