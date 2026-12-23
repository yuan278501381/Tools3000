/**
 * Tools3000 - High Performance Windows Productivity Suite
 *
 * Copyright (c) 2026 Yy1 (GitHub yuan278501381) <https://github.com/yuan278501381> & Tools3000 contributors
 *
 * Licensed under the GPL-3.0 License.
 */

#pragma once

#include "DialogEventAndLayoutPolicy.h"

#include <windows.h>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <mutex>
#include <string>
#include <thread>
#include <unordered_map>

namespace tools3000::dialog {

class DialogEngine {
public:
    static DialogEngine& instance();

    bool start();
    void stop();
    bool isRunning() const { return m_running.load(); }

    void onWinEvent(DWORD event, HWND hwnd, LONG idObject, LONG idChild);
    void refreshActiveDialogOverlay(bool clearDismissed = false);
    void notifyDialogNavigatedFolder(HWND dialogHwnd, const std::string& folderPath);
    void syncScopedHotkeys();
    void syncDirectTypeInterceptor();
    static bool shouldProcessWinEvent(DWORD event, HWND hwnd, LONG idObject, LONG idChild) noexcept;

private:
    DialogEngine() = default;
    ~DialogEngine() = default;

    static void CALLBACK WinEventProc(
        HWINEVENTHOOK hWinEventHook,
        DWORD event,
        HWND hwnd,
        LONG idObject,
        LONG idChild,
        DWORD idEventThread,
        DWORD dwmsEventTime
    );

    void handleDialogShown(HWND hwnd);
    void handleDialogHiding(HWND hwnd);
    void handleDialogDestroyed(HWND hwnd);
    void handleForegroundChange(HWND hwnd);
    void handleDialogLocationChange(HWND hwnd);
    void handleDialogInvoked(HWND hwnd, LONG idObject, LONG idChild);
    void monitorThreadMain();
    void finalizeDialog(HWND hwnd, bool windowStillReadable = false);
    void syncDynamicHooksAndTracker(bool hasActiveSessions);
    void applyDynamicHooksOnHookThread(bool enable);
    void applyScopedHotkeysOnHookThread();
    void unregisterAllScopedHotkeysOnHookThread();
    void triggerQuickJumpForActiveDialog();
    void triggerInlineSearchForActiveDialog();
    void triggerAutoSwitchForDialog(HWND targetDialog, HWND sourceFileManager);
    void scheduleNonStandardUiaVerification(HWND hwnd,
                                            DWORD processId,
                                            NonStandardDialogKind nonStdKind,
                                            bool isWpsOffice,
                                            const std::string& processName,
                                            const std::wstring& windowClassName,
                                            const std::wstring& windowTitle,
                                            DialogMode titleMode);
    bool handleDirectTypeKey(const KBDLLHOOKSTRUCT& data, WPARAM wParam);
    static HWND rootWindow(HWND hwnd);

    void hookThreadMain();

    std::atomic<bool> m_running{false};
    std::atomic<HWINEVENTHOOK> m_hookShow{nullptr};
    std::atomic<HWINEVENTHOOK> m_hookForeground{nullptr};
    std::atomic<HWINEVENTHOOK> m_hookLocation{nullptr};
    std::atomic<HWINEVENTHOOK> m_hookInvoke{nullptr};
    std::atomic<HWINEVENTHOOK> m_hookNameChange{nullptr};
    std::atomic<bool> m_dynamicHooksWanted{false};

    std::thread m_hookThread;
    std::atomic<DWORD> m_hookThreadId{0};
    std::atomic<bool> m_hookReady{false};
    bool m_quickJumpHotkeyRegistered{false};
    std::string m_registeredQuickJumpHotkey;
    bool m_inlineSearchHotkeyRegistered{false};
    std::string m_registeredInlineSearchHotkey;
    std::mutex m_hookStartupMutex;
    std::condition_variable m_hookStartupCv;

    struct DialogSession {
        HWND hwnd{nullptr};
        HWND okButtonHwnd{nullptr};
        HWND cancelButtonHwnd{nullptr};
        HWND shellViewHwnd{nullptr};
        HWND addressToolbarHwnd{nullptr};
        HWND fileNameEditHwnd{nullptr};
        RECT okButtonRect{};
        RECT cancelButtonRect{};
        RECT dialogRect{};
        RECT shellViewRect{};
        float dpiScale{1.0f};
        DWORD processId{0};
        DialogHostKind hostKind{DialogHostKind::StandardWin32};
        NonStandardDialogKind nonStandardKind{NonStandardDialogKind::None};
        bool isWpsOffice{false};
        DialogArchitecture architecture{DialogArchitecture::Unknown};
        DialogMode mode{DialogMode::Unknown};
        std::string processName;
        std::wstring windowClassName;
        std::wstring windowTitle;
        std::string restorePath;
        std::string initialFolder;
        std::string currentFolder;
        std::string initialSelection;
        std::string lastSelection;
        std::string enterObservedFolder;
        std::chrono::steady_clock::time_point discoveredAt{};
        std::chrono::steady_clock::time_point lastPoll{};
        std::chrono::steady_clock::time_point enterObservedAt{};
        std::chrono::steady_clock::time_point lastUiaVerifyAt{};
        unsigned detectionAttempts{0};
        unsigned uiaVerifyAttempts{0};
        bool initialized{false};
        bool uiaVerifyInFlight{false};
        bool uiaVerified{false};
        bool isInstaller{false};
        bool restoreAttempted{false};
        bool navigatedByAssistant{false};
        bool selectionChanged{false};
        bool escapeObserved{false};
        bool enterObserved{false};
        bool confirmed{false};
        bool cancelled{false};
        bool closeRequested{false};
        bool readableAtClose{false};
    };

    struct RejectedNonStandardEntry {
        std::wstring title;
        std::chrono::steady_clock::time_point rejectedAt{};
    };

    std::thread m_monitorThread;
    std::condition_variable m_monitorCv;
    std::unordered_map<HWND, DialogSession> m_sessions;
    std::unordered_map<HWND, RejectedNonStandardEntry> m_rejectedNonStandard;
    AutoSwitchStateMachine m_autoSwitch;
    std::atomic<bool> m_directTypeHookActive{false};
    std::atomic<DWORD> m_suppressedDirectTypeVk{0};
    std::mutex m_mutex;
};

} // namespace tools3000::dialog
