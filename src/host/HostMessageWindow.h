#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HostMessageWindow.h — 宿主隐藏消息泵窗口、电源/会话治理与冷路径工作集回收
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_HOST_HOSTMESSAGEWINDOW_H
#define TOOLS3000_HOST_HOSTMESSAGEWINDOW_H

#include <windows.h>

#include <filesystem>

namespace tools3000::host {

HWND createMessageWindow(HINSTANCE hInstance);
void registerSessionAndPowerNotifications(HWND hwnd);
void unregisterSessionAndPowerNotifications(HWND hwnd);

bool isAnyHostSurfaceActive() noexcept;
void cleanupQuietIdleWorkingSet(HWND hwnd);
void maybeRunIdleMemoryWatermarkTrim(HWND hwnd);
bool writePerformanceBaselineSnapshot(const std::filesystem::path& outputPath);

void cleanupOnSessionLock();
void cleanupOnPowerSuspend();

LRESULT CALLBACK MessageWindowProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam);

}  // namespace tools3000::host

#endif  // TOOLS3000_HOST_HOSTMESSAGEWINDOW_H
