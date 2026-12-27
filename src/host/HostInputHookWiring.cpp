// ─────────────────────────────────────────────────────────────────────────────
// HostInputHookWiring.cpp — 宿主输入总线钩子、上下文优先级与空闲热键拦截装配
// ─────────────────────────────────────────────────────────────────────────────

#include "host/HostSubsystemWiring.h"

#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/ContextualShortcutPolicy.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/InputContextBits.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/hotkey/SharedInputCoherence.h"
#include "core/utils/QuickLookCompatPipeServer.h"
#include "core/utils/QuickLookSelectionProvider.h"
#include "host/HostRuntimeState.h"
#include "ui/IClipboardPopupHost.h"
#include "ui/NativeUiHostClient.h"
#include "ui/QuickLookWindow.h"
#include "ui/ScreenAnnotatorOverlay.h"

#include <atomic>

namespace tools3000::host {

void installHostInputHooksAndInterceptors(HWND hwnd) {
    auto& state = HostRuntimeState::instance();

    // 初始化搜索窗口内快速预览快捷键无锁原子缓存（与 /search/previewShortcut 单一事实源对齐，默认 Alt+P；
    // 对未显式自定义的历史旧默认 "Alt+Space" 自动平滑迁移至 "Alt+P"，彻底解除与 Toggle Search 撞车 #105）
    {
        auto& cfg = tools3000::core::ConfigManager::instance();
        const std::string rawPreview = cfg.get<std::string>(
            "/search/previewShortcut", tools3000::core::kDefaultSearchPreviewShortcut);
        const std::string toggleSearchHk = cfg.get<std::string>(
            "/hotkeys/Toggle Search", "Alt+Space");
        const bool previewCustomized = cfg.get<bool>("/search/previewShortcutCustomized", false);
        const std::string previewStr = tools3000::core::resolveEffectiveSearchPreviewShortcut(
            rawPreview, toggleSearchHk, previewCustomized);
        if (previewStr != rawPreview) {
            cfg.set<std::string>("/search/previewShortcut", previewStr);
        }
        if (previewStr.empty()) {
            tools3000::core::KeyboardHook::instance().setSearchPreviewShortcut(tools3000::core::HotkeyDef{});
        } else if (const auto parsed = tools3000::core::HotkeyDef::fromString(previewStr);
                   parsed.has_value() &&
                   !(parsed->modifiers == tools3000::core::ModKey::Ctrl && parsed->virtualKey == VK_SPACE)) {
            tools3000::core::KeyboardHook::instance().setSearchPreviewShortcut(*parsed);
        }
    }
    tools3000::core::KeyboardHook::instance().install();
    tools3000::core::MouseHook::instance().setInjectedMousePolicy(
        tools3000::core::MouseHook::parseInjectedMousePolicy(
            tools3000::core::ConfigManager::instance().get<std::string>("/gesture/injectedMousePolicy", "auto")));
    tools3000::core::MouseHook::instance().install();

    // 6a. 最高优先级功能内上下文快捷键仲裁器（严格早于 m_hookHotkeys 与 OS RegisterHotKey，
    //     且完全脱离资源管理器 quickLookEnabled 空格预览开关门控）
    auto& arb = tools3000::core::InputArbitrator::instance();
    arb.setKeyboardSlot(
        tools3000::core::KeyboardSlotId::ContextPriority,
        [](const KBDLLHOOKSTRUCT& data, WPARAM wParam, tools3000::core::ModKey mods) -> bool {
            if (wParam != WM_KEYDOWN && wParam != WM_SYSKEYDOWN) return false;
            const uint64_t packed = tools3000::core::KeyboardHook::instance().packedSearchPreviewShortcut();
            if (!tools3000::core::matchesPackedHotkey(packed, data.vkCode, mods)) {
                return false;
            }
            auto& ql = tools3000::ui::QuickLookWindow::instance();
            const bool qlVisible = ql.isVisible();
            const bool qlPinned = qlVisible && ql.isPinned();
            const bool qlFg = qlVisible && ql.isForegroundActive();
            const bool searchFg = ql.isGpuiSearchForeground();
            const auto decision = tools3000::core::resolveSearchPreviewKeyDecision({
                .captureOverlayVisible = tools3000::core::InputArbitrator::instance().hasContextBit(
                    tools3000::core::InputContextBits::kAnyCaptureOverlayMask),
                .quickSwitchActive = tools3000::core::SharedInputCoherence::instance().isQuickSwitchActive(),
                .previewKeyMatches = true,
                .quickLookVisible = qlVisible,
                .quickLookPinned = qlPinned,
                .quickLookForeground = qlFg,
                .searchForeground = searchFg,
            });
            if (decision == tools3000::core::SearchPreviewKeyDecision::HideQuickLook) {
                tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                    tools3000::ui::QuickLookWindow::instance().hide();
                });
                return true;
            }
            if (decision == tools3000::core::SearchPreviewKeyDecision::TriggerSearchPreview) {
                tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                    tools3000::ui::NativeUiHostClient::gpuiInstance().sendEvent(
                        "search", "tools3000:triggerQuickLook", nlohmann::json::object());
                });
                return true;
            }
            return false;
        });

    arb.setKeyboardSlot(
        tools3000::core::KeyboardSlotId::KeyInterceptor,
        [hwnd, &state](const KBDLLHOOKSTRUCT& data, WPARAM wParam, tools3000::core::ModKey) -> bool {
        if (wParam != WM_KEYDOWN && wParam != WM_SYSKEYDOWN) return false;
        const DWORD vkCode = data.vkCode;

        // 1. 资源管理器/桌面裸按空格键 (Space): 触发/关闭 QuickLook 文件预览
        if (vkCode == VK_SPACE && state.quickLookEnabled.load(std::memory_order_acquire)) {
            if (!tools3000::core::InputArbitrator::instance().hasContextBit(
                    tools3000::core::InputContextBits::kAnyCaptureOverlayMask) &&
                !tools3000::core::SharedInputCoherence::instance().isQuickSwitchActive()) {
                const bool ctrlDown = (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0;
                const bool altDown = (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
                const bool shiftDown = (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
                const bool winDown = (GetAsyncKeyState(VK_LWIN) & 0x8000) != 0 ||
                                     (GetAsyncKeyState(VK_RWIN) & 0x8000) != 0;
                const bool hasMods = ctrlDown || altDown || shiftDown || winDown;
                if (!hasMods) {
                    auto& ql = tools3000::ui::QuickLookWindow::instance();
                    if (ql.isVisible()) {
                        if (ql.isGpuiSearchForeground()) {
                            return false;
                        }
                        const HWND fg = GetForegroundWindow();
                        const HWND qlHwnd = ql.getHwnd();
                        const bool quickLookFocused = fg && qlHwnd && (fg == qlHwnd || IsChild(qlHwnd, fg));
                        if (quickLookFocused) {
                            return false;
                        }
                        tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                            tools3000::ui::QuickLookWindow::instance().hide();
                        });
                        return true;
                    }
                    const HWND fgForSpace = GetForegroundWindow();
                    if (tools3000::core::QuickLookCompatPipeServer::instance().isRunning() &&
                        tools3000::core::QuickLookSelectionRegistry::isCoodeskerDesktopTakeover(fgForSpace)) {
                        return false;
                    }
                    if (tools3000::core::QuickLookSelectionRegistry::instance().canHandleForegroundFast()) {
                        tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                            const auto res = tools3000::core::QuickLookSelectionRegistry::instance()
                                                 .resolveSelectedFileExForForeground();
                            if (res.status == tools3000::core::QuickLookResolveStatus::MatchedFile &&
                                !res.filePath.empty()) {
                                tools3000::ui::QuickLookWindow::instance().show(res.filePath);
                            } else if (res.status == tools3000::core::QuickLookResolveStatus::TextInputFocused) {
                                INPUT spaceInputs[2]{};
                                spaceInputs[0].type = INPUT_KEYBOARD;
                                spaceInputs[0].ki.wVk = VK_SPACE;
                                spaceInputs[0].ki.dwExtraInfo =
                                    tools3000::core::KeyboardHook::kInternalKeyboardExtraInfoTag;
                                spaceInputs[1].type = INPUT_KEYBOARD;
                                spaceInputs[1].ki.wVk = VK_SPACE;
                                spaceInputs[1].ki.dwFlags = KEYEVENTF_KEYUP;
                                spaceInputs[1].ki.dwExtraInfo =
                                    tools3000::core::KeyboardHook::kInternalKeyboardExtraInfoTag;
                                SendInput(2, spaceInputs, sizeof(INPUT));
                            }
                        });
                        return true;
                    }
                }
            }
        }

        // 2. 纯裸按 ESC
        if (vkCode == VK_ESCAPE) {
            const bool ctrlDown = (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0;
            const bool altDown = (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
            const bool shiftDown = (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
            const bool winDown = (GetAsyncKeyState(VK_LWIN) & 0x8000) != 0 ||
                                 (GetAsyncKeyState(VK_RWIN) & 0x8000) != 0;
            if (ctrlDown || altDown || shiftDown || winDown) {
                return false;
            }
            auto& annot = tools3000::ui::ScreenAnnotatorOverlay::instance();
            if (annot.isActive()) {
                static std::atomic<uint64_t> s_lastAnnotPassthroughEscTickMs{0};
                if (!annot.isPassthrough()) {
                    s_lastAnnotPassthroughEscTickMs.store(0, std::memory_order_relaxed);
                    const HWND canvasHwnd = annot.canvasHwndForTesting();
                    if (canvasHwnd && GetForegroundWindow() == canvasHwnd) {
                        return false;
                    }
                    tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                        tools3000::ui::ScreenAnnotatorOverlay::instance().exitAndClear();
                    });
                    return true;
                }
                const uint64_t nowMs = GetTickCount64();
                const uint64_t prevMs = s_lastAnnotPassthroughEscTickMs.exchange(nowMs, std::memory_order_acq_rel);
                if (tools3000::ui::shouldExitPassthroughOnDoubleEscape(prevMs, nowMs)) {
                    s_lastAnnotPassthroughEscTickMs.store(0, std::memory_order_relaxed);
                    tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                        tools3000::ui::ScreenAnnotatorOverlay::instance().exitAndClear();
                    });
                    return true;
                }
            }
            auto& clipWnd = tools3000::ui::activeClipboardPopupHost();
            if (clipWnd.isVisible() && !clipWnd.isForegroundActive()) {
                tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                    tools3000::ui::activeClipboardPopupHost().hide();
                });
                return true;
            }
            if (tools3000::ui::QuickLookWindow::instance().isVisible()) {
                if (tools3000::ui::QuickLookWindow::instance().isForegroundActive()) {
                    return false;
                }
                tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                    tools3000::ui::QuickLookWindow::instance().hide();
                });
                return true;
            }
            tools3000::core::MainThreadDispatcher::instance().postDeferred([]() {
                tools3000::core::EventBus::instance().publish(tools3000::core::CancelTransientUiEvent{});
            });
        }

        // 3. 方向键联动
        if (vkCode == VK_UP || vkCode == VK_DOWN || vkCode == VK_LEFT || vkCode == VK_RIGHT) {
            if (tools3000::ui::QuickLookWindow::instance().isVisible()) {
                const HWND fg = GetForegroundWindow();
                const HWND qlHwnd = tools3000::ui::QuickLookWindow::instance().getHwnd();
                const bool quickLookFocused = fg && qlHwnd && (fg == qlHwnd || IsChild(qlHwnd, fg));
                if (quickLookFocused) {
                    if (vkCode == VK_UP || vkCode == VK_DOWN) {
                        const bool ctrlDown = (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0;
                        const bool altDown = (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
                        const bool winDown = (GetAsyncKeyState(VK_LWIN) & 0x8000) != 0 ||
                                             (GetAsyncKeyState(VK_RWIN) & 0x8000) != 0;
                        if ((altDown || ctrlDown) && !winDown) {
                            const int delta = (vkCode == VK_UP) ? -1 : 1;
                            tools3000::core::MainThreadDispatcher::instance().postDeferred([delta]() {
                                if (tools3000::ui::QuickLookWindow::instance().isGpuiSearchVisible()) {
                                    tools3000::ui::NativeUiHostClient::gpuiInstance().sendEvent(
                                        "search", "tools3000:stepQuickLook", {{"delta", delta}});
                                } else {
                                    tools3000::ui::QuickLookWindow::instance().stepSiblingAsync(delta);
                                }
                            });
                            return true;
                        }
                    }
                    return false;
                }
                const bool searchFocused = tools3000::ui::QuickLookWindow::instance().isGpuiSearchForeground();
                if (searchFocused && (vkCode == VK_LEFT || vkCode == VK_RIGHT)) {
                    return false;
                }
                tools3000::core::MainThreadDispatcher::instance().postDeferred([hwnd]() {
                    if (hwnd && IsWindow(hwnd)) {
                        SetTimer(hwnd, kTimerQuickLookRefresh, 35, nullptr);
                    }
                });
            }
        }

        return false;
    });
}

}  // namespace tools3000::host
