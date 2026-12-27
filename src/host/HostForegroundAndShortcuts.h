#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HostForegroundAndShortcuts.h — 宿主前台全屏守卫、工作流热键同步与窗口唤醒
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_HOST_HOSTFOREGROUNDANDSHORTCUTS_H
#define TOOLS3000_HOST_HOSTFOREGROUNDANDSHORTCUTS_H

#include <windows.h>

#include <string>

namespace tools3000::host {

HWND findGpuiSearchWindow();

void syncForegroundFullscreenState(bool forceRefresh = false);
void CALLBACK FullscreenGuardWinEventProc(
    HWINEVENTHOOK hWinEventHook,
    DWORD event,
    HWND hwnd,
    LONG idObject,
    LONG idChild,
    DWORD dwEventThread,
    DWORD dwmsEventTime);
void startFullscreenGuard(HWND hwnd);
void stopFullscreenGuard();

void syncWorkflowHotkeys();

void showSettingsWindow(const std::string& initialPage = "", const std::string& subTab = "");
void showTranslatorWindow(const std::string& initialText = "", bool autoTranslate = false);
void showSearchWindowForActiveEngine(const std::string& initialQuery = "", bool allowToggleMinimize = false);
bool openTodoWindowForView(const std::string& view = "", const std::string& taskId = "", std::string* outError = nullptr);

void releaseHostHotkeysAndMessageWindow(HWND& msgHwnd);

}  // namespace tools3000::host

#endif  // TOOLS3000_HOST_HOSTFOREGROUNDANDSHORTCUTS_H
