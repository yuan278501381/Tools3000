// ─────────────────────────────────────────────────────────────────────────────
// HostSubsystemOverlayAndServiceWiring.cpp — 聚光灯/画图/远控/剪贴板/浮层/备份与更新装配
// ─────────────────────────────────────────────────────────────────────────────

#include "host/HostSubsystemWiring.h"

#include "clipboard/ClipboardManager.h"
#include "core/backup/ConfigBackupService.h"
#include "core/config/ConfigManager.h"
#include "core/crash/CrashHandler.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/InputContextBits.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/ipc/WindowKitController.h"
#include "core/logger/Logger.h"
#include "core/remote/RemoteMasterEngine.h"
#include "core/update/UpdateChecker.h"
#include "core/utils/AutoThemeScheduler.h"
#include "core/utils/WinUtils.h"
#include "host/HostCliAndSingleInstance.h"
#include "host/HostForegroundAndShortcuts.h"
#include "host/HostIpcRouter.h"
#include "host/HostRuntimeState.h"
#include "keyboard_remapper/KeyboardRemapper.h"
#include "text_expander/TextExpanderManager.h"
#include "tray/TrayIcon.h"
#include "ui/CinemaZoomEngine.h"
#include "ui/DataDirMigrationRpc.h"
#include "ui/IClipboardPopupHost.h"
#include "ui/NativeSuperPanelHost.h"
#include "ui/NativeUiHostClient.h"
#include "ui/PasteQueueOverlay.h"
#include "ui/QuickTranslatePopupWindow.h"
#include "ui/ScreenAnnotatorOverlay.h"
#include "ui/SlintClipboardWindow.h"
#include "ui/SpotlightOverlay.h"
#include "ui/ToastOverlay.h"
#include "ui/TodoReminderService.h"

#include <algorithm>
#include <filesystem>
#include <string>

namespace tools3000::host {

void setupSpotlightSubsystem() {
    tools3000::ui::SpotlightOverlay::instance().initialize(GetModuleHandleW(nullptr));
    tools3000::core::InputArbitrator::instance().setKeyboardSlot(
        tools3000::core::KeyboardSlotId::ActivityNotify,
        [](const KBDLLHOOKSTRUCT& data, WPARAM wp, tools3000::core::ModKey) -> bool {
            if (tools3000::core::InputArbitrator::instance().hasContextBit(
                    tools3000::core::InputContextBits::kAnyCaptureOverlayMask |
                    tools3000::core::InputContextBits::kCaptureModalSuspended)) {
                return false;
            }
            tools3000::ui::SpotlightOverlay::instance().onKeyboardEvent(data.vkCode, wp);
            return false;
        });
    {
        auto& hm = tools3000::core::HotkeyManager::instance();
        hm.setExternalDoubleTapConflictChecker(nullptr);
        hm.setExternalDoubleTapYieldHandler(nullptr);

        auto s = tools3000::ui::SpotlightOverlay::instance().getSettings();
        tools3000::core::HotkeyDef initialDef{};
        if (!s.triggerHotkey.empty()) {
            if (auto parsed = tools3000::core::HotkeyDef::fromString(s.triggerHotkey)) {
                const auto conflict = hm.checkConflict(*parsed, "Toggle Spotlight");
                if (conflict.hasConflict && conflict.conflictType == "internal") {
                    LOG_WARN("[Spotlight] Initial trigger hotkey '{}' is already bound to '{}'; leaving Spotlight shortcut unbound to preserve user bindings",
                             parsed->toString(), conflict.conflictWith);
                    s.triggerHotkey.clear();
                    s.triggerDoubleCtrl = false;
                    tools3000::ui::SpotlightOverlay::instance().updateSettings(s);
                } else {
                    initialDef = *parsed;
                }
            }
        }
        hm.setHotkeyFeatureEnabled("Toggle Spotlight", s.enabled);
        hm.registerHotkey("Toggle Spotlight", initialDef, []() {
            if (tools3000::core::KeyboardHook::instance().isAnyCaptureOverlayVisible() ||
                tools3000::core::HotkeyManager::instance().isCaptureModalSuspended()) {
                return;
            }
            const auto cur = tools3000::ui::SpotlightOverlay::instance().getSettings();
            if (!cur.enabled) return;
            auto toggleAction = []() {
                if (tools3000::core::KeyboardHook::instance().isAnyCaptureOverlayVisible() ||
                    tools3000::core::HotkeyManager::instance().isCaptureModalSuspended()) {
                    return;
                }
                auto& spot = tools3000::ui::SpotlightOverlay::instance();
                if (!tools3000::ui::CinemaZoomEngine::instance().isActive() && spot.isSpotlightShowing()) {
                    spot.dismiss();
                } else {
                    spot.trigger();
                }
            };
            auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
            if (dispatcher.isInitialized()) {
                dispatcher.postDeferred(toggleAction);
            } else {
                toggleAction();
            }
        });
        hm.setHotkeyScope("Toggle Spotlight", "global");
        hm.setHotkeyArmed("Toggle Spotlight", s.enabled && !initialDef.isEmpty());
        tools3000::ui::SpotlightOverlay::instance().setHotkeyManagedByManager(true);
    }
    tools3000::core::InputArbitrator::instance().setMouseSlot(
        tools3000::core::MouseSlotId::PreIntercept,
        [](int /*nCode*/, WPARAM wParam, const MSLLHOOKSTRUCT& data) -> bool {
            if (wParam == WM_LBUTTONDOWN || wParam == WM_RBUTTONDOWN ||
                wParam == WM_MBUTTONDOWN || wParam == WM_XBUTTONDOWN ||
                wParam == WM_MOUSEWHEEL) {
                tools3000::core::KeyboardHook::instance().notifyMouseActivity();
            }
            if (wParam == WM_LBUTTONDOWN || wParam == WM_MOUSEMOVE || wParam == WM_LBUTTONUP) {
                if (tools3000::ui::ScreenAnnotatorOverlay::instance().handleZoomQuickDrawMouseEvent(wParam, data.pt)) {
                    return true;
                }
            }
            if (wParam != WM_MOUSEWHEEL) {
                return false;
            }
            if (!tools3000::ui::CinemaZoomEngine::instance().isWheelAdjustActive()) {
                return false;
            }
            if ((GetAsyncKeyState(VK_CONTROL) & 0x8000) == 0) {
                return false;
            }
            const int wheelDelta = GET_WHEEL_DELTA_WPARAM(data.mouseData);
            if (wheelDelta == 0) {
                return false;
            }
            tools3000::ui::CinemaZoomEngine::instance().adjustZoomByWheel(wheelDelta);
            return true;
        });

    tools3000::core::EventBus::instance().subscribe<tools3000::core::SpotlightStateChangedEvent>(
        [](const tools3000::core::SpotlightStateChangedEvent& e) {
            auto s = tools3000::ui::SpotlightOverlay::instance().getSettings();
            s.enabled = e.enabled;
            tools3000::ui::SpotlightOverlay::instance().updateSettings(s);
            auto& hm = tools3000::core::HotkeyManager::instance();
            hm.setHotkeyFeatureEnabled("Toggle Spotlight", e.enabled);
            hm.setHotkeyArmed("Toggle Spotlight", e.enabled && !s.triggerHotkey.empty());
            tools3000::core::MessageBridge::instance().pushEvent(
                "hotkeys:changed", {{"name", "Toggle Spotlight"}, {"armed", e.enabled && !s.triggerHotkey.empty()}});
            if (!e.enabled) {
                tools3000::ui::SpotlightOverlay::instance().dismiss();
            }
        }
    );

    tools3000::core::EventBus::instance().subscribe<tools3000::core::SpotlightHotkeyChangedEvent>(
        [](const tools3000::core::SpotlightHotkeyChangedEvent& e) {
            auto s = tools3000::ui::SpotlightOverlay::instance().getSettings();
            if (s.triggerHotkey != e.triggerHotkey || s.triggerDoubleCtrl != !e.triggerHotkey.empty()) {
                s.triggerHotkey = e.triggerHotkey;
                s.triggerDoubleCtrl = !e.triggerHotkey.empty();
                tools3000::ui::SpotlightOverlay::instance().updateSettings(s);
            }
            tools3000::core::HotkeyManager::instance().setHotkeyArmed(
                "Toggle Spotlight", s.enabled && !e.triggerHotkey.empty());
        }
    );
    HostIpcInputOverlayRoutes::registerSpotlightRoutes();
}

void setupScreenAnnotatorSubsystem() {
    auto& annot = tools3000::ui::ScreenAnnotatorOverlay::instance();
    annot.initialize(GetModuleHandleW(nullptr));
    const auto annotSettings = annot.getSettings();
    auto& hm = tools3000::core::HotkeyManager::instance();
    auto& cfg = tools3000::core::ConfigManager::instance();
    const std::string hkCfgPath = std::string("/hotkeys/") + tools3000::ui::kScreenAnnotatorHotkeyName;
    tools3000::core::HotkeyDef initialDef{};
    if (cfg.has(hkCfgPath)) {
        const std::string saved = cfg.get<std::string>(hkCfgPath, "");
        if (!saved.empty()) {
            if (auto parsed = tools3000::core::HotkeyDef::fromString(saved)) {
                initialDef = *parsed;
            }
        }
    } else if (auto parsed = tools3000::core::HotkeyDef::fromString(tools3000::ui::kDefaultScreenAnnotatorHotkey)) {
        const auto conflict = hm.checkConflict(*parsed, tools3000::ui::kScreenAnnotatorHotkeyName);
        if (!conflict.hasConflict || conflict.conflictType != "internal") {
            initialDef = *parsed;
        } else {
            LOG_WARN("[ScreenAnnotator] Default hotkey '{}' conflicts with '{}'; leaving unbound",
                     parsed->toString(), conflict.conflictWith);
        }
    }
    hm.setHotkeyFeatureEnabled(tools3000::ui::kScreenAnnotatorHotkeyName, annotSettings.enabled);
    hm.registerHotkey(tools3000::ui::kScreenAnnotatorHotkeyName, initialDef, []() {
        if (!tools3000::ui::ScreenAnnotatorOverlay::instance().getSettings().enabled) return;
        tools3000::ui::ScreenAnnotatorOverlay::instance().toggle();
    });
    hm.setHotkeyScope(tools3000::ui::kScreenAnnotatorHotkeyName, "global");
    hm.setHotkeyArmed(tools3000::ui::kScreenAnnotatorHotkeyName, annotSettings.enabled && !initialDef.isEmpty());
    HostIpcInputOverlayRoutes::registerScreenAnnotatorRoutes();
}

void setupRemoteMasterSubsystem() {
    auto& state = HostRuntimeState::instance();
    try {
        tools3000::core::RemoteMasterEngine::instance().initialize();
    } catch (const std::exception& e) {
        LOG_ERROR("[RemoteMaster] Failed to initialize: {}", e.what());
    } catch (...) {
        LOG_ERROR("[RemoteMaster] Failed to initialize: unknown exception");
    }
    tools3000::core::InputArbitrator::instance().setKeyboardSlot(
        tools3000::core::KeyboardSlotId::LowLevelKey,
        [&state](const KBDLLHOOKSTRUCT& data, WPARAM wp, tools3000::core::ModKey) -> bool {
            if (tools3000::core::RemoteMasterEngine::instance().onLowLevelKeyboardEvent(data, wp)) {
                return true;
            }
            const uint64_t ctx = tools3000::core::InputArbitrator::instance().contextBits();
            if ((ctx & (tools3000::core::InputContextBits::kRemoteSuspended |
                        tools3000::core::InputContextBits::kForegroundExcluded |
                        tools3000::core::InputContextBits::kAnyCaptureOverlayMask |
                        tools3000::core::InputContextBits::kNativeCaptureActive)) == 0ULL &&
                !state.foregroundGloballyExcluded.load(std::memory_order_acquire)) {
                const bool fsSuspended =
                    (ctx & tools3000::core::InputContextBits::kFullscreenKeyboard) != 0ULL;
                if (!fsSuspended &&
                    tools3000::clipboard::ClipboardManager::instance().handlePasteQueueLowLevelKey(data, wp)) {
                    return true;
                }
                auto& remapper = tools3000::keyboard_remapper::KeyboardRemapper::instance();
                if (remapper.isEnabled() && (!fsSuspended || remapper.hasFullscreenAllowedRules())) {
                    return remapper.handleLowLevelKey(data, wp);
                }
            }
            return false;
        });
    HostIpcInputOverlayRoutes::registerRemoteRoutes();
}

void setupClipboardSubsystem() {
    auto& clipMgr = tools3000::clipboard::ClipboardManager::instance();
    clipMgr.initialize(GetModuleHandleW(nullptr), {}, true);
    clipMgr.setChangeNotifier([](const std::string& envelope) {
        tools3000::ui::activeClipboardPopupHost().pushEventJson(envelope);
    });

    auto syncPasteQueueOverlayConfig = []() {
        const auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
        tools3000::ui::PasteQueueOverlay::DisplayConfig cfg{};
        cfg.showOverlay = s.enabled && s.pasteQueueShowOverlay;
        cfg.hijackCtrlV = s.pasteQueueHijackCtrlV;
        cfg.pasteHotkey = s.pasteQueuePasteHotkey;
        cfg.recordHotkey = s.pasteQueueRecordHotkey;
        tools3000::ui::PasteQueueOverlay::instance().updateDisplayConfig(cfg);
    };

    auto registerClipboardHotkey = [syncPasteQueueOverlayConfig]() {
        const auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
        auto& hm = tools3000::core::HotkeyManager::instance();
        hm.unregisterHotkey("Toggle Clipboard");
        hm.unregisterHotkey("Paste Queue Next");
        hm.unregisterHotkey("Toggle Paste Queue Recording");
        hm.unregisterHotkey("Paste Queue Auto-Fill Tab");
        syncPasteQueueOverlayConfig();
        if (!s.enabled) return;

        auto resolveDef = [](const std::string& raw) -> tools3000::core::HotkeyDef {
            if (raw.empty()) return tools3000::core::HotkeyDef{};
            auto parsed = tools3000::core::HotkeyDef::fromString(raw);
            return parsed ? *parsed : tools3000::core::HotkeyDef{};
        };

        hm.registerHotkey("Toggle Clipboard", resolveDef(s.hotkey), []() {
            if (!tools3000::clipboard::ClipboardManager::instance().isEnabled()) return;
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                tools3000::ui::activeClipboardPopupHost().toggle(GetModuleHandleW(nullptr));
            });
        });

        hm.registerHotkey("Paste Queue Next", resolveDef(s.pasteQueuePasteHotkey), []() {
            if (!tools3000::clipboard::ClipboardManager::instance().isEnabled()) return;
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                auto& clipHost = tools3000::ui::activeClipboardPopupHost();
                const HWND target = clipHost.isVisible()
                    ? clipHost.resolvePasteTargetHwnd()
                    : GetForegroundWindow();
                if (!tools3000::clipboard::ClipboardManager::instance().pasteNextFromQueue(target)) {
                    const auto st = tools3000::clipboard::ClipboardManager::instance().getSettings();
                    const std::wstring recKey = tools3000::core::WinUtils::utf8ToWstring(
                        st.pasteQueueRecordHotkey.empty() ? "Alt+Shift+Q" : st.pasteQueueRecordHotkey);
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                        tools3000::core::trFmtW(
                            L"粘贴队列为空：按 {0} 连复制入队，或在剪贴板多选入队",
                            L"Paste queue is empty: press {0} to record copies or select items in Clipboard",
                            {recKey})
                    });
                }
            });
        }, /*preferHook=*/true);

        hm.registerHotkey("Toggle Paste Queue Recording", resolveDef(s.pasteQueueRecordHotkey), []() {
            if (!tools3000::clipboard::ClipboardManager::instance().isEnabled()) return;
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                const bool rec = tools3000::clipboard::ClipboardManager::instance().togglePasteQueueRecording();
                const auto st = tools3000::clipboard::ClipboardManager::instance().getSettings();
                if (!st.pasteQueueShowOverlay) {
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                        rec
                            ? tools3000::core::trW(L"已开启粘贴队列录制：连续 Ctrl+C 自动入队",
                                                   L"Paste queue recording ON: press Ctrl+C to enqueue")
                            : tools3000::core::trW(L"已停止粘贴队列录制", L"Paste queue recording stopped")
                    });
                }
            });
        });

        hm.registerHotkey("Paste Queue Auto-Fill Tab", resolveDef(s.pasteQueueAutoFillHotkey), []() {
            if (!tools3000::clipboard::ClipboardManager::instance().isEnabled()) return;
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                auto& mgr = tools3000::clipboard::ClipboardManager::instance();
                const auto snap = mgr.getPasteQueueSnapshot();
                if (snap.autoFilling) {
                    mgr.stopPasteQueueAutoFill();
                    return;
                }
                auto& clipHost = tools3000::ui::activeClipboardPopupHost();
                const HWND target = clipHost.isVisible()
                    ? clipHost.resolvePasteTargetHwnd()
                    : GetForegroundWindow();
                if (!mgr.startPasteQueueAutoFillTab(target)) {
                    const auto st = mgr.getSettings();
                    const std::wstring recKey = tools3000::core::WinUtils::utf8ToWstring(
                        st.pasteQueueRecordHotkey.empty() ? "Alt+Shift+Q" : st.pasteQueueRecordHotkey);
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                        tools3000::core::trFmtW(
                            L"粘贴队列为空：按 {0} 连复制入队，或在剪贴板多选入队",
                            L"Paste queue is empty: press {0} to record copies or select items in Clipboard",
                            {recKey})
                    });
                }
            });
        });
    };
    registerClipboardHotkey();

    tools3000::core::EventBus::instance().subscribe<tools3000::core::ClipboardStateChangedEvent>(
        [registerClipboardHotkey](const tools3000::core::ClipboardStateChangedEvent& e) {
            tools3000::clipboard::ClipboardManager::instance().setEnabled(e.enabled);
            if (!e.enabled) {
                tools3000::clipboard::ClipboardManager::instance().clearPasteQueue();
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    tools3000::ui::SlintClipboardWindow::instance().cancelStartupWarmup();
                    tools3000::ui::activeClipboardPopupHost().hide();
                    tools3000::ui::destroyAllClipboardPopupHosts();
                    tools3000::ui::PasteQueueOverlay::instance().hideNow();
                });
            } else {
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    tools3000::ui::SlintClipboardWindow::instance().scheduleStartupWarmupIfEnabled();
                });
            }
            registerClipboardHotkey();
            tools3000::core::MessageBridge::instance().pushEvent(
                "hotkeys:changed", {{"source", "clipboard"}, {"enabled", e.enabled}});
        });

    tools3000::core::EventBus::instance().subscribe<tools3000::core::ClipboardHotkeysChangedEvent>(
        [syncPasteQueueOverlayConfig](const tools3000::core::ClipboardHotkeysChangedEvent& e) {
            auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
            bool changed = false;
            if (e.hasHotkey && s.hotkey != e.hotkey) {
                s.hotkey = e.hotkey;
                changed = true;
            }
            if (e.hasPasteQueuePasteHotkey && s.pasteQueuePasteHotkey != e.pasteQueuePasteHotkey) {
                s.pasteQueuePasteHotkey = e.pasteQueuePasteHotkey;
                changed = true;
            }
            if (e.hasPasteQueueRecordHotkey && s.pasteQueueRecordHotkey != e.pasteQueueRecordHotkey) {
                s.pasteQueueRecordHotkey = e.pasteQueueRecordHotkey;
                changed = true;
            }
            if (e.hasPasteQueueAutoFillHotkey && s.pasteQueueAutoFillHotkey != e.pasteQueueAutoFillHotkey) {
                s.pasteQueueAutoFillHotkey = e.pasteQueueAutoFillHotkey;
                changed = true;
            }
            if (changed) {
                (void)tools3000::clipboard::ClipboardManager::instance().updateSettings(s);
                syncPasteQueueOverlayConfig();
            }
        });

    HostIpcInputOverlayRoutes::registerClipboardRoutes(
        registerClipboardHotkey, syncPasteQueueOverlayConfig);
}

void setupOverlaysAndBackgroundServices(HWND hwnd) {
    tools3000::ui::ToastOverlay::instance().initialize(GetModuleHandleW(nullptr));
    tools3000::ui::notifyDataDirMigrationOrFallbackOnStartup();
    tools3000::ui::PasteQueueOverlay::instance().initialize(GetModuleHandleW(nullptr));
    {
        auto& pqOverlay = tools3000::ui::PasteQueueOverlay::instance();
        const auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
        pqOverlay.updateDisplayConfig({
            s.enabled && s.pasteQueueShowOverlay,
            s.pasteQueueHijackCtrlV,
            s.pasteQueuePasteHotkey,
            s.pasteQueueRecordHotkey
        });
        pqOverlay.setActionCallbacks({
            []() {
                (void)tools3000::clipboard::ClipboardManager::instance().pasteNextFromQueue(GetForegroundWindow());
            },
            []() {
                (void)tools3000::clipboard::ClipboardManager::instance().startPasteQueueAutoFillTab(GetForegroundWindow());
            },
            []() {
                tools3000::clipboard::ClipboardManager::instance().stopPasteQueueAutoFill();
            },
            []() {
                (void)tools3000::clipboard::ClipboardManager::instance().skipNextInQueue();
            },
            []() {
                tools3000::clipboard::ClipboardManager::instance().clearPasteQueue();
            },
            []() {
                tools3000::clipboard::ClipboardManager::instance().stopPasteQueueRecording();
            }
        });
        tools3000::clipboard::ClipboardManager::instance().setPasteQueueObserver(
            [](const tools3000::clipboard::PasteQueueSnapshot& snap) {
                tools3000::ui::PasteQueueOverlay::instance().updateSnapshot(snap);
            });
    }
    tools3000::ui::QuickTranslatePopupWindow::instance().initialize(GetModuleHandleW(nullptr));
    tools3000::ui::NativeSuperPanelHost::instance().initialize();

    tools3000::core::EventBus::instance().subscribe<tools3000::core::ThemeChangedEvent>(
        [](const tools3000::core::ThemeChangedEvent&) {
            tools3000::core::WindowKitController::instance().notifyHostEnvironmentChanged();
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                tools3000::ui::QuickTranslatePopupWindow::instance().reloadTheme();
                tools3000::ui::PasteQueueOverlay::instance().refreshThemeNow();
            });
        }
    );

    tools3000::core::EventBus::instance().subscribe<tools3000::core::ShowToastEvent>(
        [](const tools3000::core::ShowToastEvent& ev) {
            const auto message = ev.message;
            tools3000::core::MainThreadDispatcher::instance().post([message]() {
                tools3000::ui::ToastOverlay::instance().showToast(
                    tools3000::core::WinUtils::wstringToUtf8(message));
            });
        }
    );

    tools3000::core::EventBus::instance().subscribe<tools3000::core::ActionTriggerQuickTranslateEvent>(
        [](const tools3000::core::ActionTriggerQuickTranslateEvent& ev) {
            const POINT pt = ev.cursorPt;
            const HWND targetHwnd = ev.targetHwnd;
            tools3000::core::MainThreadDispatcher::instance().post([pt, targetHwnd]() {
                HWND fg = (targetHwnd && IsWindow(targetHwnd)) ? targetHwnd : GetForegroundWindow();
                POINT effectivePt = pt;
                if (effectivePt.x == 0 && effectivePt.y == 0) {
                    GetCursorPos(&effectivePt);
                }
                const std::string configuredKey = tools3000::core::ConfigManager::instance().get<std::string>(
                    "/hotkeys/Translate Selection", "Alt+X");
                tools3000::ui::QuickTranslatePopupWindow::instance().triggerQuickTranslate(
                    effectivePt, fg, configuredKey.empty() ? "Alt+X" : configuredKey);
            });
        }
    );

    tools3000::core::EventBus::instance().subscribe<tools3000::core::ActionOpenTranslateSettingsEvent>(
        [](const tools3000::core::ActionOpenTranslateSettingsEvent&) {
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                showSettingsWindow();
                tools3000::core::MessageBridge::instance().pushEvent("settings:navigate", {
                    {"navId", "ocr"},
                    {"subTab", "translate"}
                });
            });
        }
    );

    tools3000::ui::SlintClipboardWindow::instance().setHasImageSidecarCallback(
        [](const std::filesystem::path& imagePath) -> bool {
            if (imagePath.empty()) return false;
            const auto res = tools3000::core::MessageBridge::instance().invokeHandler(
                "capture.hasImageSidecar",
                {{"path", tools3000::core::WinUtils::wstringToUtf8(imagePath.wstring())}});
            return res.is_object() && res.value("hasSidecar", false);
        });
    tools3000::ui::SlintClipboardWindow::instance().setEditImageCallback(
        [](const std::wstring& imagePath, const std::string& sourceApp, const std::string& windowTitle) {
            if (imagePath.empty()) return;
            (void)tools3000::core::MessageBridge::instance().invokeHandler(
                "capture.editImageWithSidecar",
                {
                    {"path", tools3000::core::WinUtils::wstringToUtf8(imagePath)},
                    {"sourceApp", sourceApp},
                    {"windowTitle", windowTitle}
                });
        });
    tools3000::ui::SlintClipboardWindow::instance().scheduleStartupWarmupIfEnabled();
    if (hasCommandLineFlag(L"--show-search")) {
        showSearchWindowForActiveEngine("", false);
    }
    if (const auto initTodoList = extractCliNamedArg(L"--todo-list"); initTodoList.has_value() && !initTodoList->empty()) {
        const std::string viewUtf8 = tools3000::core::WinUtils::wstringToUtf8(*initTodoList);
        tools3000::core::MainThreadDispatcher::instance().post([viewUtf8]() {
            (void)openTodoWindowForView(viewUtf8);
        });
    }

    tools3000::ui::TodoReminderService::instance().start([](const tools3000::ui::TodoDueReminder& rem) {
        if (!tools3000::core::ConfigManager::instance().get<bool>("/plugins/todo/enabled", true)) {
            return;
        }
        tools3000::core::MainThreadDispatcher::instance().post([rem]() {
            std::string body = rem.title;
            if (!rem.dueDate.empty()) {
                body += " · 截止 " + rem.dueDate;
            }
            if (!rem.assignee.empty()) {
                body += " · 跟进人: " + rem.assignee;
            }
            tools3000::tray::TrayIcon::instance().showNotification(
                tools3000::core::UiI18n::trW(L"Tools3000 待办提醒", L"Tools3000 To Do Reminder"),
                tools3000::core::WinUtils::utf8ToWstring(body),
                NIIF_INFO,
                10000);

            if (tools3000::ui::NativeUiHostClient::isGpuiHostAvailable()) {
                auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
                if (gpui.ensureConnected(3000)) {
                    (void)gpui.sendCommand("todo", "reminderDue", {
                        {"taskId", rem.taskId},
                        {"listId", rem.listId},
                        {"title", rem.title},
                        {"dueDate", rem.dueDate},
                        {"reminderAt", rem.reminderAt},
                        {"assignee", rem.assignee},
                    });
                }
            }
        });
    });

    tools3000::core::backup::TodoReloadCallback todoReloadCb{};
    todoReloadCb.onTodoRestored = []() {
        auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
        if (gpui.isConnected()) {
            const bool sent = gpui.sendCommand("todo", "reload", nlohmann::json::object());
            LOG_INFO("Main: dispatched GPUI todo reload command after backup restore (sent={})", sent);
        }
    };
    tools3000::core::backup::ConfigBackupService::instance().setTodoReloadCallback(std::move(todoReloadCb));

    tools3000::core::backup::PostConfigSyncCallback postConfigSyncCb{};
    postConfigSyncCb.onPostConfigSync = [](const char* source) {
        const std::string srcTag = (source && source[0] != '\0') ? std::string(source) : std::string("config_sync");

        const tools3000::core::HotkeyDef superPanelFallback{
            tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, VK_SPACE};
        const std::string superPanelText = tools3000::core::ConfigManager::instance().get<std::string>(
            "/hotkeys/Super Panel", superPanelFallback.toString());
        auto& hm = tools3000::core::HotkeyManager::instance();
        if (superPanelText.empty()) {
            (void)hm.clearHotkey("Super Panel");
        } else {
            const auto targetDef =
                tools3000::core::HotkeyDef::fromString(superPanelText).value_or(superPanelFallback);
            const auto currentDef = hm.getHotkeyDef("Super Panel");
            if (!currentDef.has_value() || !(*currentDef == targetDef)) {
                (void)hm.rebindHotkey("Super Panel", targetDef);
            }
        }
        if (tools3000::ui::NativeSuperPanelHost::instance().isVisible()) {
            tools3000::ui::NativeSuperPanelHost::instance().hide();
        }

        syncWorkflowHotkeys();

        tools3000::text_expander::TextExpanderManager::instance().reloadFromConfigAndDisk();

        tools3000::ui::ScreenAnnotatorOverlay::instance().reloadFromConfig();
        const auto annotCur = tools3000::ui::ScreenAnnotatorOverlay::instance().getSettings();
        const std::string annotHkPath = std::string("/hotkeys/") + tools3000::ui::kScreenAnnotatorHotkeyName;
        const std::string annotHkText = tools3000::core::ConfigManager::instance().get<std::string>(
            annotHkPath, tools3000::ui::kDefaultScreenAnnotatorHotkey);
        bool annotHasKey = false;
        if (annotHkText.empty()) {
            (void)hm.clearHotkey(tools3000::ui::kScreenAnnotatorHotkeyName);
        } else if (const auto targetAnnot = tools3000::core::HotkeyDef::fromString(annotHkText)) {
            const auto curAnnot = hm.getHotkeyDef(tools3000::ui::kScreenAnnotatorHotkeyName);
            if (!curAnnot.has_value() || !(*curAnnot == *targetAnnot)) {
                (void)hm.rebindHotkey(tools3000::ui::kScreenAnnotatorHotkeyName, *targetAnnot);
            }
            annotHasKey = true;
        }
        hm.setHotkeyFeatureEnabled(tools3000::ui::kScreenAnnotatorHotkeyName, annotCur.enabled);
        hm.setHotkeyArmed(tools3000::ui::kScreenAnnotatorHotkeyName, annotCur.enabled && annotHasKey);

        tools3000::core::MessageBridge::instance().pushEvent("hotkeys:changed", {{"source", srcTag}});
        LOG_INFO("Main: post-config-sync reloaded super panel, workflows, and text expander (source={})", srcTag);
    };
    tools3000::core::backup::ConfigBackupService::instance().setPostConfigSyncCallback(std::move(postConfigSyncCb));

    tools3000::core::UpdateChecker::instance().initializeStartupChangelogState();
    tools3000::core::AutoThemeScheduler::instance().initialize();
    tools3000::core::UpdateChecker::instance().setExitForUpdateCallback([hwnd]() {
        tools3000::core::MainThreadDispatcher::instance().post([hwnd]() {
            if (hwnd && IsWindow(hwnd)) {
                SetTimer(hwnd, kTimerExitForUpdate, 180, nullptr);
            }
        });
    });
    tools3000::core::UpdateChecker::instance().setScheduleRetryCallback([hwnd](uint32_t delayMs) {
        tools3000::core::MainThreadDispatcher::instance().post([hwnd, delayMs]() {
            if (hwnd && IsWindow(hwnd)) {
                SetTimer(hwnd, kTimerUpdateDownloadRetry, (std::max)(1000u, delayMs), nullptr);
            }
        });
    });
    tools3000::core::UpdateChecker::instance().checkAsync(false);
    if (hwnd && IsWindow(hwnd)) {
        SetTimer(hwnd, kTimerPeriodicUpdateCheck,
                 tools3000::core::UpdateChecker::PeriodicCheckTickMs, nullptr);
    }

    tools3000::core::CrashHandler::reinstallFilter();

    tools3000::core::WinUtils::setQuietIdleTrimTrigger([hwnd](uint32_t delayMs) {
        tools3000::core::MainThreadDispatcher::instance().post([hwnd, delayMs]() {
            if (hwnd && IsWindow(hwnd)) {
                SetTimer(hwnd, kTimerQuietIdleCleanup, delayMs, nullptr);
            }
        });
    });
    tools3000::core::WinUtils::scheduleQuietIdleTrim(5500);
}

}  // namespace tools3000::host
