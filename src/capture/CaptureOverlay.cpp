#include "capture/CaptureOverlay.h"
#include "capture/CaptureBindings.h"
#include "capture/CaptureOverlayFocusPolicy.h"
#include "capture/PinBorderChromeWindow.h"
#include "core/i18n/UiI18n.h"
#include "capture/AudioCapture.h"
#include "capture/CaptureBackend.h"
#include "capture/CursorOverlay.h"
#include "capture/MarkupBaseHelper.h"
#include "capture/CaptureModelessPinHelper.h"
#include "capture/MarkupSidecarStore.h"
#include "capture/ModelessCanvasExpandHelper.h"
#include "capture/PinWindow.h"
#include "capture/WatermarkRenderer.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/utils/WinUtils.h"
#include "core/events/EventBus.h"
#include "capture/CaptureHistory.h"
#include "capture/CaptureHistoryRecallHelper.h"
#include "capture/CaptureRegionHistory.h"
#include "capture/ShortcutHintOverlay.h"
#include "capture/ScrollCapture.h"
#include "capture/ScrollCaptureEditorOverlay.h"
#include "capture/ScreenRecorder.h"
#include "capture/WgcWindowCaptureBackend.h"
#include "capture/CaptureToolbarAccessibility.h"
#include "capture/CaptureMarkupPreferences.h"
#include "capture/MarkupInpaintPipeline.h"
#include "core/stats/PerformanceMonitor.h"
#include "core/utils/DpiUtils.h"
#include "core/accessibility/OverlayAnnouncement.h"
#include "core/accessibility/OverlayUiaProvider.h"
#include "core/config/ConfigManager.h"
#include "core/config/MicroGuideState.h"
#include "core/ipc/MessageBridge.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/utils/ThemeUtils.h"

#include <opencv2/imgproc.hpp>
#include <windowsx.h>
#include <dwmapi.h>
#ifndef DWMWA_CLOAKED
#define DWMWA_CLOAKED 14
#endif
#include <algorithm>
#include <chrono>
#include <format>

namespace {

float dpiScaleAt(POINT screenPoint) {
    return tools3000::core::dpi::scaleAtPoint(screenPoint);
}

double elapsedMilliseconds(std::chrono::steady_clock::time_point started) {
    return std::chrono::duration<double, std::milli>(
        std::chrono::steady_clock::now() - started).count();
}

constexpr UINT_PTR kTimerLongCanvasAutoScrollId = 0x5CE1;

}  // namespace

namespace tools3000::capture {

namespace {
constexpr UINT WM_ACCESSIBILITY_INVOKE_TOOLBAR = WM_APP + 74;
constexpr UINT WM_INPAINT_REFINE_READY = WM_APP + 75;
static_assert(multi_monitor_policy::kCaptureElementRefinedMsg == WM_CAPTURE_ELEMENT_REFINED,
              "kCaptureElementRefinedMsg must stay 1:1 aligned with WM_CAPTURE_ELEMENT_REFINED");

std::vector<tools3000::core::accessibility::OverlayUiaAction>
toolbarUiaActions(HWND hwnd, const CaptureState& state) {
    const POINT org = state.resolveLogicalOrigin(hwnd);
    const bool zh = tools3000::core::isUiLanguageChinese();
    std::vector<tools3000::core::accessibility::OverlayUiaAction> actions;
    actions.reserve(state.toolbarButtons.size());
    for (std::size_t index = 0; index < state.toolbarButtons.size(); ++index) {
        const auto& button = state.toolbarButtons[index];
        const auto name = toolbarButtonAccessibleName(button, zh);
        const auto shortcut = toolbarButtonKeyboardShortcut(button);
        actions.push_back({
            L"Tools3000.CaptureToolbar." + std::to_wstring(index), name,
            (tools3000::core::trWCstrFor(zh, L"截图工具栏：", L"Capture Toolbar: ")) + name, shortcut, {
                org.x + static_cast<LONG>(button.rect.left),
                org.y + static_cast<LONG>(button.rect.top),
                org.x + static_cast<LONG>(button.rect.right),
                org.y + static_cast<LONG>(button.rect.bottom)},
            isToolbarButtonEnabled(button, state), isToolbarButtonSelected(button, state),
            tools3000::core::accessibility::OverlayUiaActionRole::Button,
            WM_ACCESSIBILITY_INVOKE_TOOLBAR, static_cast<WPARAM>(index)});
    }
    return actions;
}
}  // namespace

CaptureOverlay& CaptureOverlay::instance() {
    static CaptureOverlay inst;
    return inst;
}

void CaptureOverlay::setOverlayInputIsolation(bool active) {
    tools3000::core::KeyboardHook::instance().setCaptureOverlayVisible(active);
    if (m_inputIsolationActive == active) return;
    m_inputIsolationActive = active;
    tools3000::core::HotkeyManager::instance().setCaptureModalSuspended(active);
}

void CaptureOverlay::restoreFocusToActiveTextEditor() {
    if (!m_hwnd || !IsWindow(m_hwnd) || m_state.state.load() == OverlayState::Idle) return;
    if (m_state.modelessPinEdit) setOverlayInputIsolation(true);
    SetWindowPos(m_hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    (void)claimOverlayForeground(false); SetActiveWindow(m_hwnd); SetFocus(m_hwnd);
    if (m_state.activeElement && m_state.activeElement->tool == MarkupTool::Text && m_state.activeElement->isEditing) {
        m_state.activeElement->textLastCaretTick = GetTickCount(); SetTimer(m_hwnd, 1, 16, nullptr); m_input.syncImeState(m_hwnd, true);
    }
    m_renderer.invalidate();
}

void CaptureOverlay::syncCaptureTextEditingBridge(bool active) {
    auto& hk = tools3000::core::HotkeyManager::instance();
    if (!active || !m_hwnd || !IsWindow(m_hwnd) || m_state.state.load() == OverlayState::Idle) {
        hk.setCaptureTextEditingActive(false); hk.clearActiveCaptureTextTarget(m_hwnd); return;
    }
    const HWND overlayHwnd = m_hwnd; const auto alive = m_overlayAlive;
    tools3000::core::HotkeyManager::CaptureTextInsertTarget target{};
    target.overlayHwnd = overlayHwnd;
    target.insertText = [this, alive, overlayHwnd](const std::wstring& text) -> bool {
        if (!alive || !alive->load(std::memory_order_acquire) || overlayHwnd != m_hwnd || !IsWindow(overlayHwnd)) return false;
        const bool inserted = m_input.insertTextIntoActiveTextEditor(overlayHwnd, text);
        if (inserted) restoreFocusToActiveTextEditor();
        return inserted;
    };
    target.restoreFocus = [this, alive, overlayHwnd]() {
        if (alive && alive->load(std::memory_order_acquire) && overlayHwnd == m_hwnd && IsWindow(overlayHwnd)) restoreFocusToActiveTextEditor();
    };
    hk.setActiveCaptureTextTarget(std::move(target)); hk.setCaptureTextEditingActive(true);
}

bool CaptureOverlay::initialize(HINSTANCE hInstance) {
    m_hInstance = hInstance;
    ShortcutHintOverlay::instance().setOwnerActiveChecker([](ShortcutHintContext context) -> bool {
        switch (context) {
            case ShortcutHintContext::CaptureSelecting:
            case ShortcutHintContext::CaptureDragging:
            case ShortcutHintContext::CaptureSelected:
            case ShortcutHintContext::CaptureMarking:
            case ShortcutHintContext::CaptureMarkingNumber:
            case ShortcutHintContext::CaptureEditingText:
            case ShortcutHintContext::RecordSelecting:
                return CaptureOverlay::instance().state() != OverlayState::Idle &&
                       CaptureOverlay::instance().isOverlayVisible();
            case ShortcutHintContext::ScrollCapture:
                return ScrollCapture::instance().isRunning();
            case ShortcutHintContext::Recording:
            case ShortcutHintContext::RecordingPaused:
                return ScreenRecorder::instance().state() != RecordState::Idle;
            default:
                return false;
        }
    });
    ScrollCaptureEditorOverlay::instance().setBackendCallbacks(
        [](const cv::Mat& img, int frames, ScrollCaptureEditorOverlay::FinishCallback cb) {
            return CaptureOverlay::instance().startEditLongImage(img, frames, std::move(cb));
        },
        []() {
            auto& ov = CaptureOverlay::instance();
            if (ov.isLongImageEditing()) ov.cancel();
        },
        []() {
            const auto& ov = CaptureOverlay::instance();
            return ov.isLongImageEditing() && ov.isOverlayVisible();
        }
    );
    // 覆盖层是整个虚拟桌面大小。启动时创建一个隐藏的 layered D2D 窗口，
    // 在部分显卡/驱动上即使不可见也会持续触发表面合成，占满一个 CPU 核。
    // 这里只保存模块句柄，真正截图时再创建，用完立即释放。
    return m_hInstance != nullptr;
}

void CaptureOverlay::shutdown() {
    if (m_overlayAlive) {
        m_overlayAlive->store(false, std::memory_order_release);
    }
    m_state.markup.setAsyncRefineCallback(nullptr);
    InpaintAsyncRefiner::instance().invalidateSessionAndClearCache();
    ScrollCaptureEditorOverlay::instance().setBackendCallbacks(nullptr, nullptr, nullptr);
    ShortcutHintOverlay::instance().setOwnerActiveChecker(nullptr);
    ShortcutHintOverlay::instance().hide();
    const bool wasActive = m_state.state.load() != OverlayState::Idle;
    m_state.state = OverlayState::Idle;
    m_state.longCanvas.reset();
    m_editPinnedCallback = nullptr;
    m_editPinnedMarkupCallback = nullptr;
    m_editSidecarStandalone = false;
    m_editPinnedOriginalCleanBase.release();
    m_editPinnedInitialRect = {};
    m_editLongImageCallback = nullptr;
    if (wasActive || m_hwnd || m_inputIsolationActive) {
        syncCaptureTextEditingBridge(false);
        setOverlayInputIsolation(false);
    }
    ReleaseCapture();
    destroyAllOverlayWindows();
    releaseFrozenSurface();
    m_renderer.shutdown();
    if (wasActive && m_closedCallback) m_closedCallback();
}

void CaptureOverlay::resetTransientOverlayState() {
    m_editSidecarStandalone = false;
    m_state.modelessPinEdit = false;
    m_state.pinEditOrigin = {0, 0};
    m_state.clearPinEditBaseImage();
    m_state.isDraggingModelessPin = false;
    m_state.modelessPinDragLast = {0, 0};
    m_state.collage = {};
    m_state.dragging = false;
    m_state.dragSpacePanActive = false;
    m_state.aspectRatio = AspectRatioPreset::Free;
    m_state.isMarking = false;
    m_state.isDrawingMultiPointLine = false;
    m_state.multiPointDocVertices.clear();
    m_state.markupBaseReady = false;
    m_state.markupBaseRect = {0, 0, 0, 0};
    m_state.activeElement = nullptr;
    m_state.dragHandle = HitArea::None;
    m_state.isManipulating = false;
    m_state.hasManipulateStartElement = false;
    m_state.isAdjustingSelection = false;
    m_state.hasSelAdjustStart = false;
    m_state.isAdjustingCornerRadius = false;
    m_state.detectedWindow = {0, 0, 0, 0}; m_state.detectedWindowCornerRadius = 0.0f;
    m_state.detectedWindowHierarchy.clear(); m_state.detectedWindowHierarchyDescriptions.clear(); m_state.detectedWindowHierarchyRadii.clear();
    m_state.detectedWindowCandidates.clear(); m_state.detectedWindowHierarchyIndex = 0;
    m_state.detectedWindowHierarchyUserLocked = false; m_state.detectedWindowHierarchyLockAnchorScreenPt = {INT_MIN, INT_MIN};
    m_state.firstRunGuide.reset();
    m_state.animDetectedWindowRect = {0, 0, 0, 0}; m_state.targetDetectedWindowRect = {0, 0, 0, 0}; m_state.animVelocity = {0, 0, 0, 0};
    m_state.isHierarchyAnimating = false; m_state.hierarchyAnimFastExpansion = false;
    m_state.hierarchyBadgeFadeOutUntil = 0; m_state.hierarchyBadgeText.clear();
    m_state.toolbarButtons.clear(); m_state.secondaryToolbarButtons.clear(); m_state.selectionSideButtons.clear(); m_state.submenuButtons.clear();
    m_state.primaryToolbarRect = {0, 0, 0, 0}; m_state.secondaryToolbarRect = {0, 0, 0, 0}; m_state.selectionSideRect = {0, 0, 0, 0};
    m_state.toolbarGripRect = {0, 0, 0, 0}; m_state.isToolbarGripHovered = false; m_state.hasCustomToolbarPos = false;
    m_state.hasLockedToolbarAnchor = false; m_state.isDraggingToolbar = false; m_state.pressedToolbarButton.reset();
    m_state.isSelectingText = false; m_state.toolbarCustomizer.resetAll();
    m_state.sizeHudRect = {0, 0, 0, 0}; m_state.sizeHudAspectBadgeRect = {0, 0, 0, 0}; m_state.lastSizeHudEdge = -1;
    m_state.isSizeMenuOpen = false; m_state.aspectRatioPopup.reset(); m_state.sizeInlineEdit.reset(); m_state.openSubmenu = SubmenuType::None;
    m_state.stylePopover.type = StylePopoverType::None; m_state.stylePopover.isDraggingSlider = false; m_state.stylePopover.sliderTrackRect = {};
    m_state.sliderPopup.type = SliderPopupType::None; m_state.sliderPopup.isDragging = false; m_state.dropdownMenu.type = DropdownType::None;
    m_state.isErasingStroke = false; m_state.eraserStartSnapshot = {}; m_state.hasEraserSnapshot = false; m_state.eraserMutated = false; m_state.hasLastEraserPt = false;
    m_state.sourceApp.clear();
    m_state.sourceWindowTitle.clear();
    m_state.toolbarLayoutValid = false;
    m_state.toolbarLayoutLongImage = false;
    m_state.toolbarLayoutViewport = {};
    m_state.lockedToolbarViewport = {};
    m_state.hasOverrideShortcutHintBounds = false;
    m_state.overrideShortcutHintBounds = {};
    m_state.detectedQrText.clear();
    m_state.detectedQrItems.clear();
    m_state.activeQrIndex = 0;
    m_state.detectedQrIsUrl = false;
    m_state.qrChipRect = {0, 0, 0, 0};
    m_state.qrChipCopyRect = {0, 0, 0, 0};
    m_state.qrChipOpenRect = {0, 0, 0, 0};
    m_state.qrChipCycleRect = {0, 0, 0, 0};
    m_state.isQrChipHovered = false;
    m_state.isQrOpenHovered = false;
    m_state.isQrCycleHovered = false;
    m_state.qrResultPopup.reset();
    m_state.selectionQrCachedRect = {};
    ++m_state.selectionQrRequestSeq;
    m_state.textEditEnteredTick = 0;
    m_state.markup.resetSession();
    m_state.loupeToastUntil = 0;
    m_state.currentTool = MarkupTool::Rectangle;
    m_state.isMarkupToolActive = false;
    m_state.historyMode = false; m_state.historyRecall.reset();
    m_state.shiftTapCandidate = false;
    m_state.isFadingOut = false;
    m_state.fadeOutStart = 0;
    m_state.longCanvas.reset();
    m_state.recordSetup.scopeMode = RecordScopeMode::Region;
    m_state.recordSetup.targetWindowHwnd = nullptr;
    m_state.recordSetup.targetWindowTitle.clear();
    m_state.recordSetup.lockTargetWindow = false;
    m_state.recordSetup.requestOpenMoreSettings = false;
    m_state.recordSetup.requestReselectRegion = false;
    m_state.recordSetup.cachedWindows.clear();
    m_state.recordSetup.cachedMonitors.clear();
    m_state.recordModeDock = {};
    m_state.recordSetup.captureTargetAppAudioOnly =
        tools3000::core::ConfigManager::instance().get<bool>("/recording/captureTargetAppAudioOnly", true);
}

void CaptureOverlay::refreshMonitorCanvasRects() {
    m_state.monitorCanvasRects.clear();
    m_state.monitorUiScales.clear();
    int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    int vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    int vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
    if (m_state.hasLogicalCanvasBounds &&
        m_state.logicalCanvasSize.cx > 0 && m_state.logicalCanvasSize.cy > 0) {
        vx = m_state.logicalCanvasOrigin.x;
        vy = m_state.logicalCanvasOrigin.y;
        vw = m_state.logicalCanvasSize.cx;
        vh = m_state.logicalCanvasSize.cy;
    } else if (m_hwnd && IsWindow(m_hwnd)) {
        RECT winRc{};
        if (GetWindowRect(m_hwnd, &winRc) &&
            winRc.right > winRc.left && winRc.bottom > winRc.top) {
            vx = winRc.left;
            vy = winRc.top;
            vw = winRc.right - winRc.left;
            vh = winRc.bottom - winRc.top;
        }
    }
    if (vw <= 0 || vh <= 0) {
        return;
    }

    struct MonitorCanvasCtx {
        int vx = 0;
        int vy = 0;
        float vw = 0.0f;
        float vh = 0.0f;
        std::vector<D2D1_RECT_F>* out = nullptr;
        std::vector<float>* scales;
    } ctx{vx, vy, static_cast<float>(vw), static_cast<float>(vh),
          &m_state.monitorCanvasRects, &m_state.monitorUiScales};

    EnumDisplayMonitors(
        nullptr, nullptr,
        [](HMONITOR hMon, HDC, LPRECT, LPARAM lParam) -> BOOL {
            auto* c = reinterpret_cast<MonitorCanvasCtx*>(lParam);
            if (!c || !c->out) return TRUE;
            MONITORINFO mi{};
            mi.cbSize = sizeof(mi);
            if (GetMonitorInfoW(hMon, &mi)) {
                const float l = (std::max)(0.0f, static_cast<float>(mi.rcMonitor.left - c->vx));
                const float t = (std::max)(0.0f, static_cast<float>(mi.rcMonitor.top - c->vy));
                const float r = (std::min)(c->vw, static_cast<float>(mi.rcMonitor.right - c->vx));
                const float b = (std::min)(c->vh, static_cast<float>(mi.rcMonitor.bottom - c->vy));
                if (r - l >= 64.0f && b - t >= 64.0f) {
                    c->out->push_back(D2D1::RectF(l, t, r, b));
                    c->scales->push_back(core::WinUtils::getUiScaleForMonitor(hMon));
                }
            }
            return TRUE;
        },
        reinterpret_cast<LPARAM>(&ctx));
}

void CaptureOverlay::loadUserMarkupPreferences(bool preserveSavedOutputFrame) {
    auto& config = tools3000::core::ConfigManager::instance();
    loadUserMarkupPreferencesFromConfig(m_state, preserveSavedOutputFrame);
    loadBeautyShellPreferencesFromConfig(m_state.beautyShell, preserveSavedOutputFrame);

    if (preserveSavedOutputFrame) {
        m_state.cornerRadius = static_cast<float>(config.get<double>("/screenshot/cornerRadius", 0.0));
    } else {
        m_state.cornerRadius = 0.0f;
    }

    const std::string savedSizeUnit = config.get<std::string>("/capture/sizeUnit", "px");
    m_state.sizeUnit = (savedSizeUnit == "dp")
        ? CaptureState::SizeUnit::DeviceIndependentPixel
        : CaptureState::SizeUnit::Pixel;
    m_state.showPositionInHud = config.get<bool>("/capture/showSizePosition", true);
    m_state.showUnitInHud = config.get<bool>("/capture/showSizeUnit", true);
    m_state.doubleClickCopyWhileMarking = config.get<bool>("/capture/doubleClickCopyWhileMarking", true);
}

void CaptureOverlay::startSelection(
    const CaptureOptions& options,
    OverlayMode mode,
    RecordScopeMode initialRecordScope) {
    tools3000::core::TraceId::Scope scope;
    const auto totalStarted = std::chrono::steady_clock::now();

    // 记录截图前的前台窗口及其是否处于窗口化/无边框全屏态：
    // 1. 严格校验来源前台窗口非本进程、未被 DWM Cloak 隐藏且位于当前虚拟桌面，
    //    杜绝跨虚拟桌面置顶/高权限远控窗（如 ToDesk）被记录为还焦目标；
    // 2. 若当前前台覆盖整屏（如游戏无边框全屏、播放器/浏览器 F11 全屏），需在创建覆盖层后动态移除 NonRudeHWND，
    //    防止 Win11 explorer.exe (CRudeAppManager) 在 SetForegroundWindow(m_hwnd) 时退出 Rude Fullscreen 并抬起任务栏。
    HWND capturedPrevFg = GetForegroundWindow();
    if (m_hwnd && capturedPrevFg == m_hwnd) {
        capturedPrevFg = m_prevForegroundHwnd;
    }
    auto isCapturedFgValidOnCurrentDesktop = [](HWND hwnd, HWND selfHwnd) noexcept -> bool {
        if (!hwnd || !IsWindow(hwnd) || hwnd == selfHwnd ||
            !IsWindowVisible(hwnd) || IsIconic(hwnd)) {
            return false;
        }
        DWORD pid = 0;
        GetWindowThreadProcessId(hwnd, &pid);
        if (pid == GetCurrentProcessId()) {
            return false;
        }
        DWORD cloaked = 0;
        if (SUCCEEDED(DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &cloaked, sizeof(cloaked))) && cloaked != 0) {
            return false;
        }
        HWND root = GetAncestor(hwnd, GA_ROOT);
        if (root && root != hwnd && IsWindow(root)) {
            DWORD rootCloaked = 0;
            if (SUCCEEDED(DwmGetWindowAttribute(root, DWMWA_CLOAKED, &rootCloaked, sizeof(rootCloaked))) && rootCloaked != 0) {
                return false;
            }
        }
        if (!tools3000::core::WinUtils::isWindowVisibleOnCurrentDesktop(hwnd)) {
            return false;
        }
        // 排除 Windows Shell 瞬态沉浸式浮层（开始菜单 / 任务栏搜索 / 通知中心），避免截屏结束后将焦点交回已收起菜单
        const std::wstring cls = tools3000::core::WinUtils::getWindowClassName(hwnd);
        const std::string exeName = tools3000::core::WinUtils::getProcessNameFromWindow(hwnd);
        return CaptureOverlayFocusPolicy::shouldRecordAsPreviousForeground(cls, exeName);
    };
    if (!isCapturedFgValidOnCurrentDesktop(capturedPrevFg, m_hwnd)) {
        capturedPrevFg = nullptr;
    }

    // 在覆盖层接管前台与冻屏前采集真实来源前台窗口进程名与标题（自动跳过 Tools3000 自身窗口）
    const ForegroundWindowMeta capturedSourceMeta = queryCaptureSourceWindowMeta(capturedPrevFg);

    // 防御性安全重置：若上次截图/录屏覆盖层未正常清理，先执行全量复位
    if (m_hwnd || m_state.state.load() != OverlayState::Idle) {
        realCancel();
    }

    m_prevForegroundHwnd = capturedPrevFg;
    m_prevForegroundWasFullscreen = isWindowedFullscreenForeground(m_prevForegroundHwnd, m_hwnd);

    // The virtual-desktop overlay is physically pixel-sized. Scale its HUD from
    // the monitor under the pointer before DWrite resources are created, so the
    // very first frame is already correct at 125%/150%/200%.
    POINT cursorScreen{};
    GetCursorPos(&cursorScreen);
    m_state.options = options;
    // 单一事实源兜底 (#519)：任何调用方传入默认 CaptureOptions 时，均严格受 /capture/showShortcutHints 配置约束
    m_state.options.showShortcutHints =
        options.showShortcutHints &&
        tools3000::core::ConfigManager::instance().get<bool>("/capture/showShortcutHints", true);
    m_state.mode = mode;
    m_state.dpiScale = dpiScaleAt(cursorScreen);
    m_state.currentCursor = {
        cursorScreen.x - GetSystemMetrics(SM_XVIRTUALSCREEN),
        cursorScreen.y - GetSystemMetrics(SM_YVIRTUALSCREEN)};

    const auto windowStarted = std::chrono::steady_clock::now();
    if (!m_hwnd && (!m_hInstance || !createOverlayWindow(m_hInstance))) {
        m_prevForegroundHwnd = nullptr;
        m_prevForegroundWasFullscreen = false;
        LOG_ERROR("无法启动截图: 覆盖层窗口初始化失败");
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstr(L"截图界面初始化失败，请重试", L"Failed to initialize capture overlay, please retry")});
        if (m_closedCallback) m_closedCallback();
        return;
    }
    syncNonRudeWindowProp();
    tools3000::core::PerformanceMonitor::instance().recordLatency(
        "screenshot.window", elapsedMilliseconds(windowStarted));

    m_editPinnedCallback = nullptr;
    m_editLongImageCallback = nullptr;
    resetTransientOverlayState();
    m_state.collage.enabled = mode == OverlayMode::Screenshot;
    m_state.firstRunGuide.activeInSession = shouldShowCaptureFirstRunGuide(
        mode == OverlayMode::Screenshot, isEditingPinned(), m_state.isLongImageMode(),
        m_state.historyMode, m_state.modelessPinEdit, m_state.options,
        tools3000::core::MicroGuideState::shouldShow(kCaptureFirstRunGuideTipId));
    m_state.sourceApp = capturedSourceMeta.appName;
    m_state.sourceWindowTitle = capturedSourceMeta.windowTitle;
    CaptureRegionHistory::instance().resetCursor();
    m_state.state = OverlayState::Selecting;
    m_state.dragStart = {0, 0};
    m_state.dragEnd = {0, 0};
    m_state.lastMousePos = m_state.currentCursor;

    loadUserMarkupPreferences(true);

    auto& config = tools3000::core::ConfigManager::instance();
    std::string recFmt = config.get<std::string>("/recording/format", "mp4_h264");
    std::string savedVideoFmt = config.get<std::string>("/recording/videoFormat", "");
    if (recFmt != "gif") {
        if (savedVideoFmt != recFmt) {
            savedVideoFmt = recFmt;
            config.set<std::string>("/recording/videoFormat", savedVideoFmt);
        }
    } else if (savedVideoFmt.empty() || savedVideoFmt == "gif") {
        savedVideoFmt = "mp4_h264";
    }
    auto parseVideoFmt = [](const std::string& f) {
        if (f == "mp4_h265") return RecordFormat::MP4_H265;
        if (f == "webm_vp9") return RecordFormat::WebM_VP9;
        return RecordFormat::MP4_H264;
    };
    m_state.recordSetup.preferredVideoFormat = parseVideoFmt(savedVideoFmt);
    m_state.recordSetup.format = (recFmt == "gif")
        ? RecordFormat::GIF
        : m_state.recordSetup.preferredVideoFormat;
    m_state.recordSetup.fps = std::clamp(config.get<int>("/recording/fps", 30), 1, 120);
    const int bitrate = std::clamp(config.get<int>("/recording/bitrate", 8), 1, 100);
    m_state.recordSetup.bitrateMbps = bitrate;
    m_state.recordSetup.qualityLevel = recordBitrateToQualityLevel(bitrate);
    bool defaultClickEff = config.get<bool>("/spotlight/clickRippleEnabled", false);
    m_state.recordSetup.showClickEffects = config.get<bool>("/recording/showClickEffects", defaultClickEff);
    m_state.recordSetup.showClickZoom = config.get<bool>("/recording/showClickZoom", true);
    m_state.recordSetup.includeKeycast = config.get<bool>("/recording/includeKeycast", true);
    m_state.recordSetup.captureSystemAudio = config.get<bool>("/recording/captureSystemAudio", kDefaultCaptureSystemAudio);
    m_state.recordSetup.captureMicrophone = config.get<bool>("/recording/captureMicrophone", kDefaultCaptureMicrophone);
    m_state.recordSetup.microphoneDeviceId = config.get<std::string>("/recording/microphoneDeviceId", "");
    m_state.recordSetup.cachedMicDevices.clear();
    m_state.recordSetup.cachedDefaultMicName.clear();
    if (mode == OverlayMode::RecordRegion) {
        const auto allDevs = AudioCapture::devices();
        bool savedMicOnline = m_state.recordSetup.microphoneDeviceId.empty();
        for (const auto& dev : allDevs) {
            if (dev.systemAudio) continue;
            std::wstring wname = tools3000::core::WinUtils::utf8ToWstring(dev.name);
            if (wname.empty()) {
                wname = L"Microphone";
            }
            if (dev.defaultDevice && m_state.recordSetup.cachedDefaultMicName.empty()) {
                m_state.recordSetup.cachedDefaultMicName = wname;
            }
            if (!savedMicOnline && dev.id == m_state.recordSetup.microphoneDeviceId) {
                savedMicOnline = true;
            }
            m_state.recordSetup.cachedMicDevices.emplace_back(dev.id, std::move(wname));
            if (m_state.recordSetup.cachedMicDevices.size() >= 12) break;
        }
        // 外接耳机/麦克风已拔出离线时平滑回退系统默认，避免悬停显示失效设备
        if (!savedMicOnline) {
            m_state.recordSetup.microphoneDeviceId.clear();
        }
    }
    m_state.recordSetup.studioMode = config.get<bool>("/recording/studioMode", true);
    const bool autoZoomCfg = config.get<bool>("/recording/studioAutoZoom", true);
    const int savedZoomMode = std::clamp(config.get<int>("/recording/studioZoomMode", autoZoomCfg ? 1 : 0), 0, 2);
    m_state.recordSetup.zoomEffectMode = (m_state.recordSetup.studioMode && autoZoomCfg) ? (savedZoomMode == 0 ? 1 : savedZoomMode) : 0;
    m_state.recordSetup.countdownSeconds = std::clamp(config.get<int>("/recording/countdownSeconds", 3), 0, 10);
    m_state.recordSetup.hideDesktopIcons = config.get<bool>("/recording/hideDesktopIcons", false);
    m_state.recordSetup.hideTaskbar = config.get<bool>("/recording/hideTaskbar", false);
    m_state.recordSetup.typingAutoZoom = config.get<bool>("/recording/typingAutoZoom", false);
    m_state.recordSetup.voiceEnhance = config.get<bool>("/recording/voiceEnhance", true);
    m_state.recordSetup.requestOpenMoreSettings = false;
    m_state.recordSetup.requestReselectRegion = false;
    m_state.recordSetup.scopeMode = initialRecordScope;
    if (mode == OverlayMode::RecordRegion) {
        m_state.recordSetup.cachedWindows.clear();
        if (isWgcWindowCaptureSupported()) {
            const auto wins = enumerateCapturableWindows();
            m_state.recordSetup.cachedWindows.reserve((std::min)(wins.size(), size_t{20}));
            for (const auto& w : wins) {
                if (!w.hwnd || !IsWindow(w.hwnd)) continue;
                RecordWindowCandidate cand{};
                cand.hwnd = w.hwnd;
                cand.processId = w.processId;
                cand.processName = tools3000::core::WinUtils::utf8ToWstring(w.processName);
                cand.title = tools3000::core::WinUtils::utf8ToWstring(w.title);
                cand.screenBounds = RECT{w.x, w.y, w.x + w.width, w.y + w.height};
                m_state.recordSetup.cachedWindows.push_back(std::move(cand));
                if (m_state.recordSetup.cachedWindows.size() >= 20) break;
            }
        }
        m_state.recordSetup.cachedMonitors.clear();
        struct MonitorEnumCtx {
            std::vector<RecordMonitorCandidate>* out = nullptr;
            bool zh = true;
        } monCtx{&m_state.recordSetup.cachedMonitors, tools3000::core::isUiLanguageChinese()};
        EnumDisplayMonitors(
            nullptr, nullptr,
            [](HMONITOR hMon, HDC, LPRECT, LPARAM lParam) -> BOOL {
                auto* ctx = reinterpret_cast<MonitorEnumCtx*>(lParam);
                MONITORINFO mi{};
                mi.cbSize = sizeof(mi);
                if (GetMonitorInfoW(hMon, &mi) && ctx && ctx->out) {
                    const int idx = static_cast<int>(ctx->out->size()) + 1;
                    const int w = mi.rcMonitor.right - mi.rcMonitor.left;
                    const int h = mi.rcMonitor.bottom - mi.rcMonitor.top;
                    const bool isPrim = (mi.dwFlags & MONITORINFOF_PRIMARY) != 0;
                    RecordMonitorCandidate mc{};
                    mc.hmon = hMon;
                    mc.screenBounds = mi.rcMonitor;
                    mc.isPrimary = isPrim;
                    if (ctx->zh) {
                        mc.label = isPrim
                            ? std::format(L"显示器 {} (主屏 · {}×{})", idx, w, h)
                            : std::format(L"显示器 {} ({}×{})", idx, w, h);
                    } else {
                        mc.label = isPrim
                            ? std::format(L"Display {} (Primary · {}x{})", idx, w, h)
                            : std::format(L"Display {} ({}x{})", idx, w, h);
                    }
                    ctx->out->push_back(std::move(mc));
                }
                return TRUE;
            },
            reinterpret_cast<LPARAM>(&monCtx));
    }

    const auto freezeStarted = std::chrono::steady_clock::now();
    if (!freezeScreen()) {
        LOG_ERROR("无法启动截图: 桌面底图捕获或上传失败");
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstr(L"无法捕获屏幕，请重试", L"Failed to capture screen, please retry")});
        realCancel();
        return;
    }
    tools3000::core::PerformanceMonitor::instance().recordLatency(
        "screenshot.freeze", elapsedMilliseconds(freezeStarted));

    const auto uploadStarted = std::chrono::steady_clock::now();
    if (!m_renderer.updateScreenBitmap(m_state.frozenScreen)) {
        LOG_ERROR("无法启动截图: 桌面底图上传失败");
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstr(L"无法显示屏幕截图，请重试", L"Failed to render screen capture, please retry")});
        realCancel();
        return;
    }
    tools3000::core::PerformanceMonitor::instance().recordLatency(
        "screenshot.upload", elapsedMilliseconds(uploadStarted));

    m_renderer.invalidate();

    // 在截图全屏遮罩尚未显示前瞬间预采集桌面可见窗口 Z-Order 拓扑快照（零卡顿 + 零遮罩干扰）
    const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    const int vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
    if (options.autoDetectWindow) {
        m_input.beginDetectionSession(vx, vy, vw, vh, &m_state.frozenScreen, m_secondaryHwnds);
        m_input.updateWindowDetectionAtCursor(m_hwnd, cursorScreen, /*allowAsyncRefine=*/true);
    } else {
        m_input.endDetectionSession();
    }

    const RECT overlayBounds{vx, vy, vx + vw, vy + vh};
    presentAndActivateOverlay(overlayBounds, /*refreshMonitors=*/true, [&]() {
        if (m_state.options.showShortcutHints) {
            const LONG pad = static_cast<LONG>(std::lround(52.0f * (m_state.dpiScale > 0.0f ? m_state.dpiScale : 1.0f)));
            std::vector<RECT> initialAvoid = {
                RECT{cursorScreen.x - pad, cursorScreen.y - pad, cursorScreen.x + pad, cursorScreen.y + pad}
            };
            ShortcutHintOverlay::instance().show(
                mode == OverlayMode::RecordRegion
                    ? ShortcutHintContext::RecordSelecting
                    : ShortcutHintContext::CaptureSelecting,
                cursorScreen,
                initialAvoid);
        } else {
            ShortcutHintOverlay::instance().hide();
        }
    });
    CaptureInput::ensureCursorVisible();
    m_input.updateHoverCursor(m_state.currentCursor);
    if (mode == OverlayMode::Screenshot) {
        if (options.hasInitialRegion) {
            (void)m_input.applyExplicitRegionSelection(
                m_hwnd, options.initialRegion, options.initialRegionName);
        } else if (options.autoApplyLastRegion) {
            if (CaptureRegionHistory::instance().hasHistory()) {
                (void)m_input.applyHistoryRegionSelection(m_hwnd, /*stepNewer=*/false);
            } else {
                m_input.showNoHistoryRegionToast(m_hwnd);
            }
        }
    } else if (mode == OverlayMode::RecordRegion) {
        if (initialRecordScope == RecordScopeMode::Fullscreen) {
            MONITORINFO mi{};
            mi.cbSize = sizeof(mi);
            HMONITOR hMon = MonitorFromPoint(cursorScreen, MONITOR_DEFAULTTONEAREST);
            RECT monRc{vx, vy, vx + vw, vy + vh};
            if (hMon && GetMonitorInfoW(hMon, &mi)) {
                monRc = mi.rcMonitor;
            }
            m_state.dragStart = {monRc.left - vx, monRc.top - vy};
            m_state.dragEnd = {monRc.right - vx, monRc.bottom - vy};
            m_state.cornerRadius = 0.0f;
            m_state.aspectRatio = AspectRatioPreset::Free;
            m_state.recordSetup.scopeMode = RecordScopeMode::Fullscreen;
            m_state.recordSetup.lockTargetWindow = false;
            m_state.recordSetup.targetWindowHwnd = nullptr;
            m_state.recordSetup.targetWindowTitle.clear();
            m_state.state = OverlayState::Selected;
            m_state.isMarkupToolActive = false;
            m_state.toolbarLayoutValid = false;
            m_renderer.invalidate();
        } else if (initialRecordScope == RecordScopeMode::Window) {
            const bool zh = tools3000::core::isUiLanguageChinese();
            m_state.loupeToastMessage = tools3000::core::trWCstrFor(
                zh,
                L"窗口录制模式：单击任意窗口或点击顶部「选窗口」列表",
                L"Window mode: click any window or open the top Window list");
            m_state.loupeToastUntil = GetTickCount() + 2600;
            m_renderer.invalidate();
        }
    }
    tools3000::core::accessibility::announceOverlay(
        m_hwnd,
        tools3000::core::trWCstr(L"截图选区。拖动鼠标选择区域；Enter 确认；Esc 取消。", L"Capture selection. Drag to select an area; Enter to confirm; Esc to cancel.")
    );
    tools3000::core::PerformanceMonitor::instance().recordLatency(
        "screenshot", elapsedMilliseconds(totalStarted));
}

void CaptureOverlay::startEditPinned(const cv::Mat& image, const CaptureRegion& region,
                                     std::function<void(const cv::Mat& newImage)> onFinished) {
    if (image.empty() || region.width <= 0 || region.height <= 0) return;

    if (m_hwnd || m_state.state.load() != OverlayState::Idle) {
        realCancel();
    }

    POINT cursorScreen{};
    GetCursorPos(&cursorScreen);
    m_state.options = {};
    m_state.options.showShortcutHints = tools3000::core::ConfigManager::instance().get<bool>(
        "/capture/showShortcutHints", true);
    m_state.mode = OverlayMode::Screenshot;
    m_state.dpiScale = dpiScaleAt(cursorScreen);
    m_state.currentCursor = {
        cursorScreen.x - GetSystemMetrics(SM_XVIRTUALSCREEN),
        cursorScreen.y - GetSystemMetrics(SM_YVIRTUALSCREEN)};

    if (!m_hwnd && (!m_hInstance || !createOverlayWindow(m_hInstance))) {
        LOG_ERROR("无法启动贴图编辑: 覆盖层窗口初始化失败");
        if (onFinished) onFinished(cv::Mat{});
        return;
    }

    m_editPinnedCallback = std::move(onFinished);
    m_editPinnedMarkupCallback = nullptr;
    m_editPinnedOriginalCleanBase.release();
    m_editPinnedInitialRect = {};
    m_editLongImageCallback = nullptr;
    resetTransientOverlayState();
    m_state.state = OverlayState::Selected;
    m_state.overlayShowTick = GetTickCount();
    loadUserMarkupPreferences(false);

    const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    m_state.dragStart = { region.x - vx, region.y - vy };
    m_state.dragEnd = { m_state.dragStart.x + region.width, m_state.dragStart.y + region.height };

    if (!freezeScreen()) {
        LOG_ERROR("无法捕获屏幕底图用于贴图编辑");
        realCancel();
        return;
    }

    // 将贴图原图覆盖至对应选区区域（兼容缩放后的贴图尺寸，并确保 3 通道与 4 通道类型严格对齐）
    cv::Rect roi(m_state.dragStart.x, m_state.dragStart.y, region.width, region.height);
    roi &= cv::Rect(0, 0, m_state.frozenScreen.cols, m_state.frozenScreen.rows);
    if (roi.width > 0 && roi.height > 0 && !image.empty() && !m_state.frozenScreen.empty()) {
        try {
            cv::Mat targetImage = image;
            if (targetImage.cols != roi.width || targetImage.rows != roi.height) {
                cv::resize(targetImage, targetImage, roi.size(), 0, 0, cv::INTER_LINEAR);
            }
            const int targetChannels = m_state.frozenScreen.channels();
            if (targetChannels == 4 && targetImage.channels() == 3) {
                cv::cvtColor(targetImage, targetImage, cv::COLOR_BGR2BGRA);
            } else if (targetChannels == 3 && targetImage.channels() == 4) {
                cv::cvtColor(targetImage, targetImage, cv::COLOR_BGRA2BGR);
            } else if (targetChannels == 1 && targetImage.channels() != 1) {
                cv::cvtColor(targetImage, targetImage, cv::COLOR_BGR2GRAY);
            }
            if (targetImage.type() == m_state.frozenScreen.type()) {
                targetImage.copyTo(m_state.frozenScreen(roi));
            } else {
                targetImage.convertTo(targetImage, m_state.frozenScreen.type());
                targetImage.copyTo(m_state.frozenScreen(roi));
            }
        } catch (const std::exception& ex) {
            LOG_ERROR("贴图编辑底图复制异常: {}", ex.what());
        } catch (...) {
            LOG_ERROR("贴图编辑底图复制发生未知异常");
        }
    }

    if (!m_renderer.updateScreenBitmap(m_state.frozenScreen)) {
        LOG_ERROR("贴图编辑底图上传失败");
        realCancel();
        return;
    }

    m_renderer.invalidate();
    m_input.endDetectionSession();

    const RECT pinnedEditBounds{
        GetSystemMetrics(SM_XVIRTUALSCREEN),
        GetSystemMetrics(SM_YVIRTUALSCREEN),
        GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN),
        GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN)};
    presentAndActivateOverlay(pinnedEditBounds, /*refreshMonitors=*/true, [&]() {
        if (m_state.options.showShortcutHints) {
            ShortcutHintOverlay::instance().show(ShortcutHintContext::CaptureSelected, cursorScreen, {});
        } else {
            ShortcutHintOverlay::instance().hide();
        }
    });
    CaptureInput::ensureCursorVisible();
    m_input.updateHoverCursor(m_state.currentCursor);
    tools3000::core::accessibility::announceOverlay(
        m_hwnd,
        tools3000::core::trWCstr(L"截图标注。使用工具栏完成标注；Enter 确认；Esc 取消。", L"Capture annotation. Use the toolbar to annotate; Enter to confirm; Esc to cancel.")
    );
}

void CaptureOverlay::startEditPinnedMarkup(
    const cv::Mat& cleanBaseImage,
    const std::vector<MarkupElement>& existingElements,
    const CaptureRegion& pinScreenRect,
    EditPinnedMarkupCallback onFinished) {
    tools3000::core::TraceId::Scope scope;
    if (cleanBaseImage.empty() || cleanBaseImage.cols <= 0 || cleanBaseImage.rows <= 0) {
        if (onFinished) onFinished(false, {}, {}, {});
        return;
    }

    if (m_hwnd || m_state.state.load() != OverlayState::Idle) {
        realCancel();
    }

    const int imgW = cleanBaseImage.cols;
    const int imgH = cleanBaseImage.rows;
    const int pinCenterX = pinScreenRect.x + pinScreenRect.width / 2;
    const int pinCenterY = pinScreenRect.y + pinScreenRect.height / 2;
    HMONITOR hMon = nullptr;
    const RECT overlayBounds = modeless_pin_helper::computeModelessOverlayBounds(pinScreenRect, hMon);
    const int monW = static_cast<int>(overlayBounds.right - overlayBounds.left);
    const int monH = static_cast<int>(overlayBounds.bottom - overlayBounds.top);

    // 超出单屏物理尺寸的贴图（如 0.35x 缩小的超长截图）自动切入 1:1 长画布精修工作台，同样 100% 复用 F1 工具栏
    if (imgW > monW || imgH > monH) {
        if (!startEditLongImage(cleanBaseImage, 1, nullptr)) {
            if (onFinished) onFinished(false, {}, {}, {});
            return;
        }
        m_editLongImageCallback = nullptr;
        m_editPinnedMarkupCallback = std::move(onFinished);
        m_editPinnedOriginalCleanBase = cleanBaseImage.clone();
        m_editPinnedInitialRect = cv::Rect(0, 0, imgW, imgH);
        if (!existingElements.empty()) {
            m_state.markup.importElements(existingElements);
        }
        m_renderer.markMarkupDirty();
        m_renderer.invalidate();
        return;
    }

    POINT cursorScreen{};
    GetCursorPos(&cursorScreen);
    m_state.options = {};
    m_state.options.autoDetectWindow = false;
    m_state.options.showShortcutHints = false;
    m_state.mode = OverlayMode::Screenshot;
    m_state.dpiScale = tools3000::core::WinUtils::getUiScaleForMonitor(hMon);
    m_state.currentCursor = {cursorScreen.x - overlayBounds.left, cursorScreen.y - overlayBounds.top};

    HINSTANCE hInst = m_hInstance ? m_hInstance : GetModuleHandleW(nullptr);
    if (!createOverlayWindow(hInst, &overlayBounds, /*layeredPerPixelAlpha=*/true)) {
        LOG_ERROR("Failed to initialize transparent modeless overlay window for pinned markup editing");
        if (onFinished) onFinished(false, {}, {}, {});
        return;
    }

    m_editPinnedCallback = nullptr;
    m_editPinnedMarkupCallback = std::move(onFinished);
    m_editPinnedOriginalCleanBase = cleanBaseImage.clone();
    m_editLongImageCallback = nullptr;
    m_lastEditPinnedScreenRect = pinScreenRect;
    resetTransientOverlayState();
    m_state.modelessPinEdit = true;
    m_state.setPinEditBaseImage(cleanBaseImage);
    m_state.state = OverlayState::Selected;
    m_state.overlayShowTick = GetTickCount();
    loadUserMarkupPreferences(false);
    // 直接展开完整 F1 标注工具栏 + 次级属性栏，开箱即画
    m_state.isMarkupToolActive = true;

    // 尽量保持在贴图原屏幕左上角 1:1 展开（仅在缩放过或贴边溢出时平滑锚回屏幕内），零桌面冻结
    int screenLeft = (pinScreenRect.width == imgW && pinScreenRect.height == imgH)
        ? pinScreenRect.x
        : (pinCenterX - imgW / 2);
    int screenTop = (pinScreenRect.width == imgW && pinScreenRect.height == imgH)
        ? pinScreenRect.y
        : (pinCenterY - imgH / 2);
    screenLeft = std::clamp(screenLeft, static_cast<int>(overlayBounds.left), static_cast<int>(overlayBounds.right - imgW));
    screenTop = std::clamp(screenTop, static_cast<int>(overlayBounds.top), static_cast<int>(overlayBounds.bottom - imgH));

    m_state.dragStart = {screenLeft - overlayBounds.left, screenTop - overlayBounds.top};
    m_state.dragEnd = {m_state.dragStart.x + imgW, m_state.dragStart.y + imgH};
    m_state.pinEditOrigin = m_state.dragStart;
    m_editPinnedInitialRect = cv::Rect(m_state.dragStart.x, m_state.dragStart.y, imgW, imgH);

    modeless_canvas_expand::syncModelessPreviewMarkupBase(
        m_state,
        m_editPinnedInitialRect,
        tools3000::core::NativeThemePalette::isEffectiveDarkMode(),
        /*forceRebuild=*/true);
    if (!existingElements.empty()) {
        m_state.markup.importElements(existingElements);
    }
    m_renderer.markMarkupDirty();

    if (!m_renderer.updateScreenBitmap(m_state.pinEditBaseImage)) {
        LOG_ERROR("Failed to upload pin clean base bitmap for modeless markup editing");
        realCancel();
        return;
    }
    m_renderer.updateBlurredBackdropForScreenRect(overlayBounds);

    const bool isZh = tools3000::core::isUiLanguageChinese();
    m_state.loupeToastMessage = tools3000::core::trWCstrFor(
        isZh,
        L"非模态二次标注 · 点击外部照常操作其他窗口 · Alt+拖移贴图",
        L"Modeless Annotate · Click outside to work freely · Alt+Drag to move");
    m_state.loupeToastUntil = GetTickCount() + 2200;

    presentAndActivateOverlay(overlayBounds, /*refreshMonitors=*/false, [&]() {
        ShortcutHintOverlay::instance().hide();
    });
    if (m_hwnd && IsWindow(m_hwnd)) {
        SetTimer(m_hwnd, 1, 16, nullptr);
    }
    CaptureInput::ensureCursorVisible();
    m_input.updateHoverCursor(m_state.currentCursor);
    tools3000::core::accessibility::announceOverlay(
        m_hwnd,
        tools3000::core::trWCstr(L"贴图非模态标注。使用完整截屏工具栏标注；Enter 确认；Esc 取消。", L"Modeless pin annotation. Use full capture toolbar to annotate; Enter to confirm; Esc to cancel.")
    );
}

bool CaptureOverlay::startEditLongImage(
    const cv::Mat& stitchedImage,
    int frameCount,
    std::function<void(const cv::Mat& finalImage, ScrollFinishAction action, int frameCount)> onFinished) {
    tools3000::core::TraceId::Scope scope;
    if (stitchedImage.empty() || stitchedImage.cols <= 0 || stitchedImage.rows <= 0) {
        return false;
    }

    if (m_hwnd || m_state.state.load() != OverlayState::Idle) {
        realCancel();
    }

    releaseFrozenSurface();
    cv::Mat bgra;
    if (stitchedImage.channels() == 4) {
        bgra = stitchedImage.clone();
    } else if (stitchedImage.channels() == 3) {
        cv::cvtColor(stitchedImage, bgra, cv::COLOR_BGR2BGRA);
    } else if (stitchedImage.channels() == 1) {
        cv::cvtColor(stitchedImage, bgra, cv::COLOR_GRAY2BGRA);
    } else {
        bgra = stitchedImage.clone();
    }
    if (!bgra.isContinuous()) {
        bgra = bgra.clone();
    }
    if (bgra.empty()) {
        return false;
    }

    POINT cursorScreen{};
    GetCursorPos(&cursorScreen);
    HMONITOR hMon = MonitorFromPoint(cursorScreen, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    RECT monRect{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
    if (hMon && GetMonitorInfoW(hMon, &mi)) {
        monRect = mi.rcMonitor;
    }
    // FocusAssistAvoidance: 物理高度主动缩减 1px，避免被 Windows Shell 误判为全屏独占触发专注助手免打扰
    RECT winBounds{
        monRect.left,
        monRect.top,
        std::max(monRect.left + 320L, monRect.right),
        std::max(monRect.top + 240L, monRect.bottom - 1L)
    };

    m_state.options = {};
    m_state.options.autoDetectWindow = false;
    m_state.options.showShortcutHints = tools3000::core::ConfigManager::instance().get<bool>(
        "/capture/showShortcutHints", true);
    m_state.mode = OverlayMode::Screenshot;
    m_state.dpiScale = dpiScaleAt(cursorScreen);
    m_state.currentCursor = {
        cursorScreen.x - winBounds.left,
        cursorScreen.y - winBounds.top
    };

    HINSTANCE hInst = m_hInstance ? m_hInstance : GetModuleHandleW(nullptr);
    if (!m_hwnd && (!hInst || !createOverlayWindow(hInst, &winBounds))) {
        LOG_ERROR("无法启动长截图精修工作台: 覆盖层窗口初始化失败");
        releaseFrozenSurface();
        return false;
    }

    m_editPinnedCallback = nullptr;
    m_editPinnedMarkupCallback = nullptr;
    m_editPinnedOriginalCleanBase.release();
    m_editPinnedInitialRect = {};
    m_editLongImageCallback = std::move(onFinished);
    resetTransientOverlayState();
    loadUserMarkupPreferences(false);

    m_state.frozenScreen = std::move(bgra);
    m_state.state = OverlayState::Selected;
    m_state.overlayShowTick = GetTickCount();
    m_state.lastMousePos = m_state.currentCursor;
    m_state.dragStart = {0, 0};
    m_state.dragEnd = {m_state.frozenScreen.cols, m_state.frozenScreen.rows};
    ScrollCropRange initialCrop{};
    if (ScrollCaptureEditorOverlay::instance().consumePendingInitialCropRange(initialCrop)) {
        const auto clamped = ScrollCaptureEditorOverlay::clampScrollCropRange(
            initialCrop, m_state.frozenScreen.cols, m_state.frozenScreen.rows);
        if (clamped.croppedWidth() > 0 && clamped.croppedHeight() > 0) {
            m_state.dragStart = {clamped.leftCol, clamped.topRow};
            m_state.dragEnd = {clamped.rightCol, clamped.bottomRow};
        }
    }

    m_state.longCanvas.active = true;
    m_state.longCanvas.frameCount = std::max(1, frameCount);
    m_state.longCanvas.docWidth = m_state.frozenScreen.cols;
    m_state.longCanvas.docHeight = m_state.frozenScreen.rows;
    m_state.longCanvas.zoom = 0.0f; // 首帧在 updateLongCanvasLayout 中自动计算最佳阅读适宽缩放
    m_state.longCanvas.fitZoom = 1.0f;
    m_state.longCanvas.scrollX = 0.0f;
    m_state.longCanvas.scrollY = 0.0f;

    syncMarkupBase(
        m_state.frozenScreen,
        cv::Rect(0, 0, m_state.frozenScreen.cols, m_state.frozenScreen.rows),
        m_state.markupBaseReady,
        m_state.markupBaseRect,
        m_state.markup);

    if (!m_renderer.updateScreenBitmap(m_state.frozenScreen)) {
        LOG_ERROR("长截图精修工作台底图上传失败");
        m_editLongImageCallback = nullptr;
        realCancel();
        return false;
    }

    m_renderer.invalidate();

    presentAndActivateOverlay(winBounds, /*refreshMonitors=*/false, [&]() {
        if (m_state.options.showShortcutHints) {
            ShortcutHintOverlay::instance().show(ShortcutHintContext::CaptureSelected, cursorScreen, {});
        } else {
            ShortcutHintOverlay::instance().hide();
        }
    });
    CaptureInput::ensureCursorVisible();
    m_input.updateHoverCursor(m_state.currentCursor);
    tools3000::core::accessibility::announceOverlay(
        m_hwnd,
        tools3000::core::trWCstr(L"长截图精修工作台。拖动上下标尺无损裁切首尾，使用底部工具栏添加文字、序号与全部标注；Enter 完成；Esc 取消。", L"Long screenshot studio. Drag top and bottom handles to trim, use the toolbar to annotate; Enter to finish; Esc to cancel.")
    );
    LOG_INFO("长截图精修工作台已打开: 尺寸={}x{}, 拼接帧数={}",
             m_state.frozenScreen.cols, m_state.frozenScreen.rows, m_state.longCanvas.frameCount);
    return true;
}

bool CaptureOverlay::startEditHistoryImage(
    const cv::Mat& image,
    const CaptureRegion& region,
    const std::string& sourceApp,
    const std::string& windowTitle) {
    tools3000::core::TraceId::Scope scope;
    if (image.empty() || image.cols <= 0 || image.rows <= 0) {
        return false;
    }

    if (m_hwnd || m_state.state.load() != OverlayState::Idle) {
        realCancel();
    }

    const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    const int vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
    const int imgW = image.cols;
    const int imgH = image.rows;

    auto buildHistoryEditOptions = []() {
        auto& cfg = tools3000::core::ConfigManager::instance();
        CaptureOptions opts;
        const std::string fmt = cfg.get<std::string>("/capture/format", "png");
        if (fmt == "jpg" || fmt == "jpeg") opts.format = ImageFormat::JPEG;
        else if (fmt == "webp") opts.format = ImageFormat::WebP;
        else if (fmt == "bmp") opts.format = ImageFormat::BMP;
        else opts.format = ImageFormat::PNG;
        opts.quality = std::clamp(cfg.get<int>("/capture/quality", 90), 1, 100);
        opts.copyToClipboard = cfg.get<bool>("/capture/copyToClipboard", true);
        opts.saveToFile = cfg.get<bool>("/capture/saveToFile", true);
        opts.savePath.clear();
        opts.autoDetectWindow = false;
        opts.showShortcutHints = cfg.get<bool>("/capture/showShortcutHints", true);
        opts.recordHistory = true;
        opts.filenameTemplate = cfg.get<std::string>("/capture/filenameTemplate", "Tools3000_{datetime}");
        return opts;
    };

    // 若历史图像超出当前虚拟桌面尺寸（如历史中的长截图），自动无缝切入长画布模式，同时保持标准截图交付管线
    if (vw > 0 && vh > 0 && (imgW > vw || imgH > vh)) {
        if (!startEditLongImage(image, 1, nullptr)) {
            return false;
        }
        m_editLongImageCallback = nullptr;
        m_state.options = buildHistoryEditOptions();
        m_state.sourceApp = sourceApp;
        m_state.sourceWindowTitle = windowTitle;
        return true;
    }

    POINT cursorScreen{};
    GetCursorPos(&cursorScreen);
    m_state.options = buildHistoryEditOptions();
    m_state.mode = OverlayMode::Screenshot;
    m_state.dpiScale = dpiScaleAt(cursorScreen);
    m_state.currentCursor = {cursorScreen.x - vx, cursorScreen.y - vy};

    HINSTANCE hInst = m_hInstance ? m_hInstance : GetModuleHandleW(nullptr);
    if (!m_hwnd && (!hInst || !createOverlayWindow(hInst))) {
        LOG_ERROR("Failed to initialize overlay window for history image editing");
        return false;
    }

    m_editPinnedCallback = nullptr;
    m_editPinnedMarkupCallback = nullptr;
    m_editPinnedOriginalCleanBase.release();
    m_editPinnedInitialRect = {};
    m_editLongImageCallback = nullptr;
    resetTransientOverlayState();
    m_state.sourceApp = sourceApp;
    m_state.sourceWindowTitle = windowTitle;
    m_state.state = OverlayState::Selected;
    m_state.overlayShowTick = GetTickCount();
    loadUserMarkupPreferences(false);

    // 优先尝试在当前光标所在显示器工作区居中 1:1 展开，若原选区完全位于当前工作区内也可自然复用原位置
    HMONITOR hMon = MonitorFromPoint(cursorScreen, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    RECT workRect{vx, vy, vx + vw, vy + vh};
    if (hMon && GetMonitorInfoW(hMon, &mi)) {
        workRect = mi.rcWork;
    }
    const int workW = (std::max)(1, static_cast<int>(workRect.right - workRect.left));
    const int workH = (std::max)(1, static_cast<int>(workRect.bottom - workRect.top));

    int screenLeft = workRect.left + (workW - imgW) / 2;
    int screenTop = workRect.top + (workH - imgH) / 2;
    const bool regionFitsVirtually =
        region.isValid() &&
        region.width == imgW &&
        region.height == imgH &&
        region.x >= vx &&
        region.y >= vy &&
        region.x + imgW <= vx + vw &&
        region.y + imgH <= vy + vh;
    if (regionFitsVirtually) {
        screenLeft = region.x;
        screenTop = region.y;
    } else if (imgW <= workW && imgH <= workH) {
        screenLeft = std::clamp(screenLeft, static_cast<int>(workRect.left), static_cast<int>(workRect.right - imgW));
        screenTop = std::clamp(screenTop, static_cast<int>(workRect.top), static_cast<int>(workRect.bottom - imgH));
    }
    screenLeft = std::clamp(screenLeft, vx, vx + (std::max)(0, vw - imgW));
    screenTop = std::clamp(screenTop, vy, vy + (std::max)(0, vh - imgH));

    m_state.dragStart = {screenLeft - vx, screenTop - vy};
    m_state.dragEnd = {m_state.dragStart.x + imgW, m_state.dragStart.y + imgH};

    if (!freezeScreen()) {
        LOG_ERROR("Failed to freeze screen for history image editing");
        realCancel();
        return false;
    }

    const cv::Rect roi(m_state.dragStart.x, m_state.dragStart.y, imgW, imgH);
    const cv::Rect clippedRoi = roi & cv::Rect(0, 0, m_state.frozenScreen.cols, m_state.frozenScreen.rows);
    if (clippedRoi.width > 0 && clippedRoi.height > 0 && !m_state.frozenScreen.empty()) {
        try {
            cv::Mat targetImage = image;
            if (targetImage.cols != clippedRoi.width || targetImage.rows != clippedRoi.height) {
                cv::resize(targetImage, targetImage, clippedRoi.size(), 0, 0, cv::INTER_AREA);
            }
            const int targetChannels = m_state.frozenScreen.channels();
            if (targetChannels == 4 && targetImage.channels() == 3) {
                cv::cvtColor(targetImage, targetImage, cv::COLOR_BGR2BGRA);
            } else if (targetChannels == 3 && targetImage.channels() == 4) {
                cv::cvtColor(targetImage, targetImage, cv::COLOR_BGRA2BGR);
            } else if (targetChannels == 1 && targetImage.channels() != 1) {
                cv::cvtColor(targetImage, targetImage, cv::COLOR_BGR2GRAY);
            }
            if (targetImage.type() == m_state.frozenScreen.type()) {
                targetImage.copyTo(m_state.frozenScreen(clippedRoi));
            } else {
                targetImage.convertTo(targetImage, m_state.frozenScreen.type());
                targetImage.copyTo(m_state.frozenScreen(clippedRoi));
            }
        } catch (const std::exception& ex) {
            LOG_ERROR("History image base copy failed: {}", ex.what());
        }
    }

    syncMarkupBase(
        m_state.frozenScreen,
        clippedRoi,
        m_state.markupBaseReady,
        m_state.markupBaseRect,
        m_state.markup);
    m_renderer.markMarkupDirty();

    if (!m_renderer.updateScreenBitmap(m_state.frozenScreen)) {
        LOG_ERROR("Failed to upload frozen screen bitmap for history image editing");
        realCancel();
        return false;
    }

    m_renderer.invalidate();
    m_input.endDetectionSession();

    const RECT historyBounds{vx, vy, vx + vw, vy + vh};
    presentAndActivateOverlay(historyBounds, /*refreshMonitors=*/true, [&]() {
        if (m_state.options.showShortcutHints) {
            ShortcutHintOverlay::instance().show(ShortcutHintContext::CaptureSelected, cursorScreen, {});
        } else {
            ShortcutHintOverlay::instance().hide();
        }
    });
    CaptureInput::ensureCursorVisible();
    m_input.updateHoverCursor(m_state.currentCursor);
    tools3000::core::accessibility::announceOverlay(
        m_hwnd,
        tools3000::core::trWCstr(L"截图标注。使用工具栏完成标注；Enter 确认；Esc 取消。", L"Capture annotation. Use the toolbar to annotate; Enter to confirm; Esc to cancel.")
    );
    LOG_INFO("History image annotation opened: {}x{}, sourceApp={}", imgW, imgH, sourceApp);
    return true;
}

bool CaptureOverlay::startEditImageWithSidecar(
    const cv::Mat& image, const std::string& sourceApp, const std::string& windowTitle) {
    tools3000::core::TraceId::Scope scope;
    if (image.empty() || image.cols <= 0 || image.rows <= 0) return false;
    cv::Mat cleanBase;
    std::vector<MarkupElement> existingElements;
    const bool hasSidecar = MarkupSidecarStore::loadSidecarForMat(image, cleanBase, existingElements);
    const cv::Mat& baseToEdit = (hasSidecar && !cleanBase.empty()) ? cleanBase : image;

    POINT cursorScreen{};
    GetCursorPos(&cursorScreen);
    HMONITOR hMon = MonitorFromPoint(cursorScreen, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    RECT workRect{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
    if (hMon && GetMonitorInfoW(hMon, &mi)) workRect = mi.rcWork;
    const int left = workRect.left + ((std::max)(1, static_cast<int>(workRect.right - workRect.left)) - baseToEdit.cols) / 2;
    const int top = workRect.top + ((std::max)(1, static_cast<int>(workRect.bottom - workRect.top)) - baseToEdit.rows) / 2;
    startEditPinnedMarkup(baseToEdit, existingElements, CaptureRegion{left, top, baseToEdit.cols, baseToEdit.rows, 0.0f}, nullptr);
    if (m_state.state.load() == OverlayState::Idle) return false;

    m_editSidecarStandalone = true;
    m_state.sourceApp = sourceApp;
    m_state.sourceWindowTitle = windowTitle;
    const bool isZh = tools3000::core::isUiLanguageChinese();
    m_state.loupeToastMessage = hasSidecar
        ? tools3000::core::trWCstrFor(isZh, L"已恢复可编辑矢量图层 · 拖动选区边缘可扩展画布", L"Editable vector layers restored · Drag edges to expand canvas")
        : tools3000::core::trWCstrFor(isZh, L"非模态标注模式 · 拖动选区边缘可扩展画布", L"Modeless Annotate · Drag edges to expand canvas");
    m_state.loupeToastUntil = GetTickCount() + 2400;
    m_renderer.invalidate();
    LOG_INFO("Sidecar image re-annotate opened: {}x{}, sidecarHit={}, elements={}, longCanvas={}",
             baseToEdit.cols, baseToEdit.rows, hasSidecar, existingElements.size(), m_state.isLongImageMode());
    return true;
}

bool CaptureOverlay::startEditImageFileWithSidecar(
    const std::wstring& imagePath, const std::string& sourceApp, const std::string& windowTitle) {
    if (imagePath.empty()) return false;
    cv::Mat loaded;
    if (!MarkupSidecarStore::loadImageFileAsMat(std::filesystem::path(imagePath), loaded) || loaded.empty()) {
        const bool isZh = tools3000::core::isUiLanguageChinese();
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"无法加载该图片，请检查文件是否存在", L"Failed to load image; please check if the file exists")});
        LOG_WARN("Sidecar image re-annotate failed: unable to decode image file");
        return false;
    }
    return startEditImageWithSidecar(loaded, sourceApp, windowTitle);
}

void CaptureOverlay::releaseFrozenSurface() {
    m_state.frozenScreen.release(); m_state.historyRecall.reset();
    ++m_state.selectionOcrRequestSeq;
    m_state.selectionOcrBlocks.clear();
    m_state.selectionOcrCachedRect = {0, 0, 0, 0};
    m_state.selectionOcrReady = false;
    m_state.selectionOcrInFlight = false;
    m_state.isTextMarkupStreaming = false;
    m_state.liveTextMarkupPreviewSpans.clear();
    m_frozenSurface.reset();
}

void CaptureOverlay::cancel() {
    realCancel();
}

void CaptureOverlay::setShortcutHintsEnabled(bool enabled) {
    m_state.options.showShortcutHints = enabled;
    if (!enabled) {
        ShortcutHintOverlay::instance().hide();
        return;
    }
    const auto current = m_state.state.load();
    if (current == OverlayState::Idle || !isOverlayVisible()) return;
    ShortcutHintContext context = ShortcutHintContext::CaptureSelecting;
    if (m_state.mode == OverlayMode::RecordRegion) {
        context = ShortcutHintContext::RecordSelecting;
    } else if (current == OverlayState::Selected || current == OverlayState::Marking) {
        context = ShortcutHintContext::CaptureSelected;
    }
    ShortcutHintOverlay::instance().show(context);
    m_renderer.invalidate();
}

void CaptureOverlay::cleanupAfterDelivery(bool trimMemory) {
    stopFocusRetryTimer();
    m_shellDismissEscapeSent = false;
    m_suppressSyntheticEscUntilTick = 0;
    setOverlayInputIsolation(false);
    m_state.dragging = false;
    m_state.dragSpacePanActive = false;
    m_state.pressedToolbarButton.reset();
    m_state.isSelectingText = false;
    m_state.isDraggingToolbar = false;
    m_state.isErasingStroke = false;
    m_state.stylePopover.type = StylePopoverType::None;
    m_state.stylePopover.isDraggingSlider = false;
    m_state.sliderPopup.type = SliderPopupType::None;
    m_state.sliderPopup.isDragging = false;
    m_state.dropdownMenu.type = DropdownType::None;
    m_state.toolbarCustomizer.resetAll();
    m_state.isMarking = false;
    m_state.isManipulating = false;
    m_state.hasManipulateStartElement = false;
    m_state.isAdjustingSelection = false;
    m_state.hasSelAdjustStart = false;
    m_state.isAdjustingCornerRadius = false;
    m_state.isHierarchyAnimating = false;
    m_state.shiftTapCandidate = false;
    m_state.isFadingOut = false;
    m_state.animDetectedWindowRect = {};
    m_state.targetDetectedWindowRect = {};
    m_state.animVelocity = {};
    m_state.longCanvas.reset();
    m_state.toolbarLayoutLongImage = false;
    m_state.modelessPinEdit = false;
    m_state.pinEditOrigin = {0, 0};
    m_state.clearPinEditBaseImage();
    m_state.isDraggingModelessPin = false;
    m_state.modelessPinDragLast = {0, 0};
    if (m_hwnd) {
        KillTimer(m_hwnd, 1);
        KillTimer(m_hwnd, kTimerLongCanvasAutoScrollId);
        KillTimer(m_hwnd, CaptureRenderer::kFramePacingTimerId);
    }
    destroyAllOverlayWindows();
    m_input.endDetectionSession();
    m_state.markup.resetSession();
    InpaintAsyncRefiner::instance().invalidateSessionAndClearCache();
    m_state.detectedWindowHierarchy.clear();
    m_state.detectedWindowHierarchyDescriptions.clear();
    m_state.detectedWindowHierarchyRadii.clear();
    m_state.detectedWindow = {};
    releaseFrozenSurface();
    if (m_closedCallback) m_closedCallback();

    if (trimMemory) {
        // 冷路径异步退场：严禁在 ShowToastEvent 尚未渲染弹出前同步执行 trimWorkingSet（会触发 40~150ms
        // 进程工作集扫描与软缺页，直接拖慢首次截图完成反馈与剪贴板粘贴手感）；改由冷态防抖定时回收。
        tools3000::core::WinUtils::scheduleQuietIdleTrim(1200);
    }
}

namespace {

enum class ForegroundRestoreAction : int {
    KeepCurrent = 0,
    RestorePrevTarget = 1,
    FallbackCurrentDesktop = 2,
};

ForegroundRestoreAction evaluateForegroundRestoreAction(
    bool hasValidPrevFg,
    bool prevFgIsSelfProcess,
    bool prevFgVisibleOnCurrentDesktop,
    bool prevWasFullscreen,
    bool curFgIsNull,
    bool curFgIsSelfOverlay,
    bool curFgIsSelfOtherWindow,
    bool curFgVisibleOnCurrentDesktop,
    bool switchingToSelfDialog) noexcept {
    // 若正在切入本进程其他弹窗（OCR/贴图/演播室/另存为）或前台已落至本进程其他可见窗口，绝不抢焦
    if (switchingToSelfDialog || curFgIsSelfOtherWindow) {
        return ForegroundRestoreAction::KeepCurrent;
    }

    const bool canRestorePrev =
        hasValidPrevFg && !prevFgIsSelfProcess && prevFgVisibleOnCurrentDesktop;
    const bool currentFgUnsafe = curFgIsNull || !curFgVisibleOnCurrentDesktop;

    if (canRestorePrev) {
        if (prevWasFullscreen || curFgIsSelfOverlay || currentFgUnsafe) {
            return ForegroundRestoreAction::RestorePrevTarget;
        }
        return ForegroundRestoreAction::KeepCurrent;
    }

    if (currentFgUnsafe && !curFgIsSelfOverlay) {
        return ForegroundRestoreAction::FallbackCurrentDesktop;
    }
    return ForegroundRestoreAction::KeepCurrent;
}

bool isHwndCloaked(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return false;
    DWORD cloaked = 0;
    if (SUCCEEDED(DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &cloaked, sizeof(cloaked))) && cloaked != 0) {
        return true;
    }
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (root && root != hwnd && IsWindow(root)) {
        DWORD rootCloaked = 0;
        if (SUCCEEDED(DwmGetWindowAttribute(root, DWMWA_CLOAKED, &rootCloaked, sizeof(rootCloaked))) && rootCloaked != 0) {
            return true;
        }
    }
    return false;
}

bool isSelfProcessWindow(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return false;
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    return pid == GetCurrentProcessId();
}

HWND findCurrentDesktopFallbackForeground(HWND excludeHwnd) noexcept {
    struct EnumCtx {
        HWND exclude = nullptr;
        DWORD selfPid = 0;
        HWND found = nullptr;
    } ctx{excludeHwnd, GetCurrentProcessId(), nullptr};

    EnumWindows(
        [](HWND hwnd, LPARAM lParam) -> BOOL {
            auto* c = reinterpret_cast<EnumCtx*>(lParam);
            if (!c || !hwnd || hwnd == c->exclude || !IsWindow(hwnd)) {
                return TRUE;
            }
            if (!IsWindowVisible(hwnd) || IsIconic(hwnd)) {
                return TRUE;
            }
            DWORD pid = 0;
            GetWindowThreadProcessId(hwnd, &pid);
            if (pid == c->selfPid) {
                return TRUE;
            }
            const LONG_PTR exStyle = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if ((exStyle & WS_EX_TOOLWINDOW) != 0 || (exStyle & WS_EX_NOACTIVATE) != 0) {
                return TRUE;
            }
            if (isHwndCloaked(hwnd) ||
                !tools3000::core::WinUtils::isWindowVisibleOnCurrentDesktop(hwnd)) {
                return TRUE;
            }
            RECT rc{};
            if (!GetWindowRect(hwnd, &rc) || (rc.right - rc.left) < 32 || (rc.bottom - rc.top) < 32) {
                return TRUE;
            }
            c->found = hwnd;
            return FALSE;
        },
        reinterpret_cast<LPARAM>(&ctx));

    if (ctx.found && IsWindow(ctx.found)) {
        return ctx.found;
    }
    HWND shellWnd = GetShellWindow();
    if (shellWnd && IsWindow(shellWnd) && !isHwndCloaked(shellWnd)) {
        return shellWnd;
    }
    return nullptr;
}

}  // namespace

extern "C" __declspec(dllexport) int Tools3000CaptureEvalForegroundRestoreDecision(
    bool hasValidPrevFg,
    bool prevFgIsSelfProcess,
    bool prevFgVisibleOnCurrentDesktop,
    bool prevWasFullscreen,
    bool curFgIsNull,
    bool curFgIsSelfOverlay,
    bool curFgIsSelfOtherWindow,
    bool curFgVisibleOnCurrentDesktop,
    bool switchingToSelfDialog) noexcept {
    return static_cast<int>(evaluateForegroundRestoreAction(
        hasValidPrevFg,
        prevFgIsSelfProcess,
        prevFgVisibleOnCurrentDesktop,
        prevWasFullscreen,
        curFgIsNull,
        curFgIsSelfOverlay,
        curFgIsSelfOtherWindow,
        curFgVisibleOnCurrentDesktop,
        switchingToSelfDialog));
}

bool CaptureOverlay::isWindowedFullscreenForeground(HWND fgHwnd, HWND selfHwnd) noexcept {
    if (!fgHwnd || !IsWindow(fgHwnd) || fgHwnd == selfHwnd ||
        !IsWindowVisible(fgHwnd) || IsIconic(fgHwnd) || isHwndCloaked(fgHwnd)) {
        return false;
    }
    if (fgHwnd == GetDesktopWindow() || fgHwnd == GetShellWindow()) {
        return false;
    }
    DWORD fgPid = 0;
    GetWindowThreadProcessId(fgHwnd, &fgPid);
    if (fgPid == GetCurrentProcessId()) {
        return false;
    }
    wchar_t clsName[128]{};
    const int clsLen = GetClassNameW(fgHwnd, clsName, static_cast<int>(std::size(clsName)));
    if (clsLen > 0) {
        if (_wcsicmp(clsName, L"Progman") == 0 ||
            _wcsicmp(clsName, L"WorkerW") == 0 ||
            _wcsicmp(clsName, L"Shell_TrayWnd") == 0 ||
            _wcsicmp(clsName, L"Shell_SecondaryTrayWnd") == 0 ||
            _wcsicmp(clsName, L"NotifyIconOverflowWindow") == 0) {
            return false;
        }
    }
    RECT fgRect{};
    if (!GetWindowRect(fgHwnd, &fgRect)) {
        return false;
    }
    HMONITOR hMon = MonitorFromWindow(fgHwnd, MONITOR_DEFAULTTONEAREST);
    if (!hMon) {
        return false;
    }
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    if (!GetMonitorInfoW(hMon, &mi)) {
        return false;
    }
    const bool coversFullMonitor =
        (fgRect.left <= mi.rcMonitor.left + 1 &&
         fgRect.top <= mi.rcMonitor.top + 1 &&
         fgRect.right >= mi.rcMonitor.right - 1 &&
         fgRect.bottom >= mi.rcMonitor.bottom - 1);
    if (!coversFullMonitor) {
        return false;
    }
    const bool workAreaSmallerThanMonitor =
        (mi.rcWork.left > mi.rcMonitor.left ||
         mi.rcWork.top > mi.rcMonitor.top ||
         mi.rcWork.right < mi.rcMonitor.right ||
         mi.rcWork.bottom < mi.rcMonitor.bottom);
    const LONG_PTR style = GetWindowLongPtrW(fgHwnd, GWL_STYLE);
    const bool looksStandardMaximized =
        IsZoomed(fgHwnd) &&
        ((style & WS_CAPTION) == WS_CAPTION) &&
        ((style & WS_THICKFRAME) != 0);
    return workAreaSmallerThanMonitor || !looksStandardMaximized;
}

void CaptureOverlay::syncNonRudeWindowProp() noexcept {
    auto applyProp = [&](HWND h) noexcept {
        if (!h || !IsWindow(h)) return;
        if (m_prevForegroundWasFullscreen) {
            RemovePropW(h, L"NonRudeHWND");
        } else {
            SetPropW(h, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
        }
    };
    applyProp(m_hwnd);
    for (HWND sec : m_secondaryHwnds) {
        applyProp(sec);
    }
}

void CaptureOverlay::restoreFullscreenForeground(HWND prevFg, bool wasFullscreen) noexcept {
    HWND curFg = GetForegroundWindow();
    const bool curFgIsNull = (curFg == nullptr || !IsWindow(curFg));
    const bool curFgIsSelfOverlay = (!curFgIsNull && m_hwnd != nullptr && curFg == m_hwnd);
    const bool curFgVisibleOnCurrent =
        (!curFgIsNull && !isHwndCloaked(curFg) &&
         tools3000::core::WinUtils::isWindowVisibleOnCurrentDesktop(curFg));
    const bool curFgIsSelfOther =
        (!curFgIsNull && !curFgIsSelfOverlay && isSelfProcessWindow(curFg) && curFgVisibleOnCurrent);

    const bool hasValidPrev =
        (prevFg != nullptr && IsWindow(prevFg) && prevFg != m_hwnd &&
         IsWindowVisible(prevFg) && !IsIconic(prevFg));
    const bool prevIsSelf = hasValidPrev && isSelfProcessWindow(prevFg);
    const bool prevVisibleOnCurrent =
        hasValidPrev && !isHwndCloaked(prevFg) &&
        tools3000::core::WinUtils::isWindowVisibleOnCurrentDesktop(prevFg);

    const ForegroundRestoreAction action = evaluateForegroundRestoreAction(
        hasValidPrev,
        prevIsSelf,
        prevVisibleOnCurrent,
        wasFullscreen,
        curFgIsNull,
        curFgIsSelfOverlay,
        curFgIsSelfOther,
        curFgVisibleOnCurrent,
        /*switchingToSelfDialog=*/false);

    if (action == ForegroundRestoreAction::RestorePrevTarget) {
        if (curFg != prevFg) {
            SetForegroundWindow(prevFg);
        }
    } else if (action == ForegroundRestoreAction::FallbackCurrentDesktop) {
        if (HWND fallbackHwnd = findCurrentDesktopFallbackForeground(m_hwnd)) {
            SetForegroundWindow(fallbackHwnd);
        }
    }
}

void CaptureOverlay::stopFocusRetryTimer() noexcept {
    m_focusRetryCount = 0;
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, CaptureOverlayFocusPolicy::kFocusRetryTimerId);
    }
}

bool CaptureOverlay::claimOverlayForeground(bool allowShellDismissBoost) noexcept {
    if (!m_hwnd || !IsWindow(m_hwnd)) {
        return false;
    }
    auto isOverlayForeground = [this]() noexcept -> bool {
        const HWND fg = GetForegroundWindow();
        return isOwnedOverlayHwnd(fg) || (fg != nullptr && m_hwnd != nullptr && IsChild(m_hwnd, fg) != FALSE);
    };
    auto tryRaiseAndFocus = [this]() noexcept {
        SetWindowPos(m_hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        BringWindowToTop(m_hwnd);
        SetForegroundWindow(m_hwnd);
        syncSecondaryWindowsTopmost();
    };

    auto isWindowShellTransient = [](HWND candidate) noexcept -> bool {
        if (!candidate || !IsWindow(candidate)) return false;
        const HWND root = GetAncestor(candidate, GA_ROOT);
        const HWND target = (root && IsWindow(root)) ? root : candidate;
        DWORD pid = 0;
        GetWindowThreadProcessId(target, &pid);
        if (pid == 0 || pid == GetCurrentProcessId()) return false;
        return CaptureOverlayFocusPolicy::isShellTransientOverlayWindow(
            tools3000::core::WinUtils::getWindowClassName(target),
            tools3000::core::WinUtils::getProcessNameFromWindow(target));
    };

    const HWND initialFg = GetForegroundWindow();
    const bool initialFgShellTransient = isWindowShellTransient(initialFg);
    POINT cursorPt{};
    const bool cursorOverShellTransient =
        (GetCursorPos(&cursorPt) != FALSE) && isWindowShellTransient(WindowFromPoint(cursorPt));

    // Issue #370 终极破带：Win11 开始菜单 / 任务栏搜索位于高于 ZBID_DESKTOP 的 ZBID_IMMERSIVE_START，
    // 只要未真正收起就会死死盖在冻屏覆盖层之上并截走区域内全部鼠标事件（WM_CANCELMODE 对 XAML 开始菜单无效）。
    // 此时冻屏底图已 100% 锁定开始菜单像素并展示于底层，发送一次带保护窗的合成 Escape 促其优雅退出 Immersive Band，
    // 0 闪烁无缝交棒给截屏覆盖层。
    if (CaptureOverlayFocusPolicy::shouldDismissShellOverlayWithEscape(
            allowShellDismissBoost,
            initialFgShellTransient,
            cursorOverShellTransient,
            m_shellDismissEscapeSent)) {
        m_shellDismissEscapeSent = true;
        m_suppressSyntheticEscUntilTick =
            GetTickCount64() + CaptureOverlayFocusPolicy::kSyntheticEscSuppressWindowMs;
        if (initialFg && IsWindow(initialFg) && initialFgShellTransient) {
            PostMessageW(initialFg, WM_CANCELMODE, 0, 0);
        }
        INPUT escInputs[2]{};
        escInputs[0].type = INPUT_KEYBOARD;
        escInputs[0].ki.wVk = VK_ESCAPE;
        escInputs[0].ki.dwExtraInfo = CaptureOverlayFocusPolicy::kInternalKeyboardExtraTag;
        escInputs[1].type = INPUT_KEYBOARD;
        escInputs[1].ki.wVk = VK_ESCAPE;
        escInputs[1].ki.dwFlags = KEYEVENTF_KEYUP;
        escInputs[1].ki.dwExtraInfo = CaptureOverlayFocusPolicy::kInternalKeyboardExtraTag;
        SendInput(2, escInputs, sizeof(INPUT));
        Sleep(12);
    }

    AllowSetForegroundWindow(ASFW_ANY);
    AllowSetForegroundWindow(GetCurrentProcessId());
    LockSetForegroundWindow(LSFW_UNLOCK);

    auto isOverlayForegroundAndUncovered = [&]() noexcept -> bool {
        if (!isOverlayForeground()) return false;
        POINT pt{};
        if (GetCursorPos(&pt) != FALSE && isWindowShellTransient(WindowFromPoint(pt))) {
            return false;
        }
        return true;
    };

    // Tier 1: 直接合法置顶与前台激活
    tryRaiseAndFocus();
    if (isOverlayForegroundAndUncovered()) {
        return true;
    }

    // Tier 2: 无副作用按键破锁（严禁调用 SwitchToThisWindow(hwnd, TRUE)，避免 Win11 26100+ 触发 ForegroundStaging 保护带）
    const bool physAltDown = (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
    const auto pulseKind = CaptureOverlayFocusPolicy::selectUnlockPulse(physAltDown);
    if (pulseKind == CaptureOverlayFocusPolicy::UnlockPulseKind::MaskedLeftAlt) {
        INPUT inputs[4]{};
        for (auto& inp : inputs) {
            inp.type = INPUT_KEYBOARD;
            inp.ki.dwExtraInfo = CaptureOverlayFocusPolicy::kInternalKeyboardExtraTag;
        }
        inputs[0].ki.wVk = VK_LMENU;
        inputs[0].ki.wScan = CaptureOverlayFocusPolicy::kLeftAltScanCode;
        inputs[1].ki.wVk = CaptureOverlayFocusPolicy::kAltSuppressMaskVk;
        inputs[2].ki.wVk = CaptureOverlayFocusPolicy::kAltSuppressMaskVk;
        inputs[2].ki.dwFlags = KEYEVENTF_KEYUP;
        inputs[3].ki.wVk = VK_LMENU;
        inputs[3].ki.wScan = CaptureOverlayFocusPolicy::kLeftAltScanCode;
        inputs[3].ki.dwFlags = KEYEVENTF_KEYUP;
        SendInput(4, inputs, sizeof(INPUT));
    } else {
        INPUT inputs[2]{};
        inputs[0].type = INPUT_KEYBOARD;
        inputs[0].ki.wVk = VK_F24;
        inputs[0].ki.dwExtraInfo = CaptureOverlayFocusPolicy::kInternalKeyboardExtraTag;
        inputs[1].type = INPUT_KEYBOARD;
        inputs[1].ki.wVk = VK_F24;
        inputs[1].ki.dwFlags = KEYEVENTF_KEYUP;
        inputs[1].ki.dwExtraInfo = CaptureOverlayFocusPolicy::kInternalKeyboardExtraTag;
        SendInput(2, inputs, sizeof(INPUT));
    }
    Sleep(1);
    tryRaiseAndFocus();
    if (isOverlayForegroundAndUncovered()) {
        return true;
    }

    // Tier 3: 若前台线程未假死，短时 AttachThreadInput 共享输入状态直夺前台（覆盖 Win11 StartMenuExperienceHost）
    const HWND fg = GetForegroundWindow();
    const DWORD curTid = GetCurrentThreadId();
    DWORD fgPid = 0;
    const DWORD fgTid = (fg && IsWindow(fg)) ? GetWindowThreadProcessId(fg, &fgPid) : 0;
    const bool fgIsShellTransient = (fg && fgPid != 0 && fgPid != GetCurrentProcessId())
        ? CaptureOverlayFocusPolicy::isShellTransientOverlayWindow(
              tools3000::core::WinUtils::getWindowClassName(fg),
              tools3000::core::WinUtils::getProcessNameFromWindow(fg))
        : false;

    if (fgTid != 0 && fgTid != curTid && !IsHungAppWindow(fg)) {
        const bool attached = (AttachThreadInput(curTid, fgTid, TRUE) != FALSE);
        tryRaiseAndFocus();
        if (attached) {
            AttachThreadInput(curTid, fgTid, FALSE);
        }
        if (isOverlayForegroundAndUncovered()) {
            return true;
        }
    }

    // Tier 4（仅在冻屏完成后且前台明确为开始菜单/任务栏搜索等 Shell 瞬态高 Band 窗时）:
    // 异步投递 WM_CANCELMODE 促使其退出 Immersive Z-Order Band，再立即抬升本覆盖层获焦。
    if (allowShellDismissBoost && fgIsShellTransient && fg && IsWindow(fg)) {
        PostMessageW(fg, WM_CANCELMODE, 0, 0);
        Sleep(2);
        tryRaiseAndFocus();
    }

    return isOverlayForegroundAndUncovered();
}

void CaptureOverlay::presentAndActivateOverlay(
    const RECT& bounds,
    bool refreshMonitors,
    const std::function<void()>& updateHints) {
    if (!m_hwnd || !IsWindow(m_hwnd)) {
        return;
    }
    stopFocusRetryTimer();
    m_shellDismissEscapeSent = false;
    m_suppressSyntheticEscUntilTick = 0;
    const int width = (std::max)(1, static_cast<int>(bounds.right - bounds.left));
    const int height = (std::max)(1, static_cast<int>(bounds.bottom - bounds.top));

    if (m_renderer.isLayeredPerPixelAlpha()) {
        SetWindowPos(m_hwnd, HWND_TOPMOST, bounds.left, bounds.top, width, height, SWP_NOACTIVATE);
        if (refreshMonitors) refreshMonitorCanvasRects();
        setOverlayInputIsolation(true);
        if (updateHints) updateHints();
        m_renderer.render(m_state);
        SetWindowPos(m_hwnd, HWND_TOPMOST, bounds.left, bounds.top, width, height, SWP_SHOWWINDOW | SWP_NOACTIVATE);
    } else {
        // 纯不透明多屏/单屏 DirectFlip 零闪黑呈现：
        // 先将首帧绘制到每块物理屏独立 DXGI SwapChain，再同步置顶显现全部视口，彻底消除 WS_EX_LAYERED 拷贝与首帧黑闪！
        if (refreshMonitors) refreshMonitorCanvasRects();
        setOverlayInputIsolation(true);
        if (updateHints) updateHints();
        m_renderer.markAllViewportsDirty();
        m_renderer.render(m_state, nullptr);

        const CaptureMonitorViewportSpec* primarySpec = findViewportSpecByHwnd(m_hwnd);
        if (primarySpec && m_monitorPlan.usePerMonitorWindows) {
            SetWindowPos(
                m_hwnd, HWND_TOPMOST,
                primarySpec->screenRect.left, primarySpec->screenRect.top,
                primarySpec->width, primarySpec->height,
                SWP_SHOWWINDOW | SWP_NOACTIVATE);
            showOrHideSecondaryWindows(true);
        } else {
            SetWindowPos(m_hwnd, HWND_TOPMOST, bounds.left, bounds.top, width, height, SWP_SHOWWINDOW | SWP_NOACTIVATE);
        }
        if (!m_renderer.isMultiViewportActive() && !m_renderer.isUsingDirectComposition()) {
            RedrawWindow(m_hwnd, nullptr, nullptr, RDW_INVALIDATE | RDW_UPDATENOW | RDW_ALLCHILDREN);
        }
    }

    // 必须先成功夺取前台焦点（促使 Win11 开始菜单退出 Immersive Band），再执行 SetActiveWindow / SetFocus；
    // 严禁在用户尚未按下鼠标左键前盲目预占 SetCapture，避免拖拽选区时与系统捕获状态打架。
    const bool claimed = claimOverlayForeground(/*allowShellDismissBoost=*/true);
    SetActiveWindow(m_hwnd);
    SetFocus(m_hwnd);

    if (!claimed) {
        m_focusRetryCount = 0;
        const HWND currentFg = GetForegroundWindow();
        DWORD fgPid = 0;
        if (currentFg) GetWindowThreadProcessId(currentFg, &fgPid);
        LOG_WARN(
            "CaptureOverlay initial foreground claim deferred (fgClass={}, fgPid={}); scheduling short focus retry",
            currentFg ? tools3000::core::WinUtils::wstringToUtf8(tools3000::core::WinUtils::getWindowClassName(currentFg)) : "none",
            fgPid);
        SetTimer(
            m_hwnd,
            CaptureOverlayFocusPolicy::kFocusRetryTimerId,
            CaptureOverlayFocusPolicy::kFocusRetryIntervalMs,
            nullptr);
    }
}

void CaptureOverlay::realCancel() {
    stopFocusRetryTimer();
    m_shellDismissEscapeSent = false;
    m_suppressSyntheticEscUntilTick = 0;
    HWND prevFg = std::exchange(m_prevForegroundHwnd, nullptr);
    const bool prevWasFullscreen = std::exchange(m_prevForegroundWasFullscreen, false);

    if (m_state.state.load() != OverlayState::Idle &&
        m_state.hasActiveBaseImage() &&
        m_state.mode != OverlayMode::RecordRegion) {
        saveUserMarkupPreferences(m_state);
    }
    syncCaptureTextEditingBridge(false);
    setOverlayInputIsolation(false);
    ShortcutHintOverlay::instance().hide();
    auto editPinnedCb = std::move(m_editPinnedCallback);
    m_editPinnedCallback = nullptr;
    auto editPinnedMarkupCb = std::move(m_editPinnedMarkupCallback);
    m_editPinnedMarkupCallback = nullptr;
    m_editSidecarStandalone = false;
    m_editPinnedOriginalCleanBase.release();
    m_editPinnedInitialRect = {};
    const int savedLongFrames = m_state.longCanvas.frameCount;
    auto editLongCb = std::move(m_editLongImageCallback);
    m_editLongImageCallback = nullptr;

    m_state.state = OverlayState::Idle;
    m_state.dragging = false;
    m_state.dragSpacePanActive = false;
    m_state.pressedToolbarButton.reset();
    m_state.isSelectingText = false;
    m_state.isDraggingToolbar = false;
    m_state.isErasingStroke = false;
    m_state.stylePopover.type = StylePopoverType::None;
    m_state.stylePopover.isDraggingSlider = false;
    m_state.sliderPopup.type = SliderPopupType::None;
    m_state.sliderPopup.isDragging = false;
    m_state.dropdownMenu.type = DropdownType::None;
    m_state.toolbarCustomizer.resetAll();
    m_state.isMarking = false;
    m_state.isManipulating = false;
    m_state.hasManipulateStartElement = false;
    m_state.isAdjustingSelection = false;
    m_state.hasSelAdjustStart = false;
    m_state.isAdjustingCornerRadius = false;
    m_state.isFadingOut = false;
    ReleaseCapture();
    SetCursor(LoadCursor(nullptr, IDC_ARROW));

    const bool shouldRestoreForeground = (!editPinnedCb && !editPinnedMarkupCb && !editLongCb);
    if (shouldRestoreForeground) {
        // 阶段 1（隐藏前持锁直交）：覆盖层仍处前台时主动将 Foreground Lock 移交给当前虚拟桌面原窗口，
        // 从根源阻止 ShowWindow(SW_HIDE) 触发全局 Z-Order 搜索而落到另一虚拟桌面的置顶/高权限远控窗。
        restoreFullscreenForeground(prevFg, prevWasFullscreen);
    }
    showOrHideSecondaryWindows(false);
    if (m_hwnd) {
        tools3000::core::accessibility::hideOverlay(m_hwnd);
        ShowWindow(m_hwnd, SW_HIDE);
    }
    if (shouldRestoreForeground) {
        // 阶段 2（隐藏后防穿透复核）：若隐藏后前台悬空或飘移至跨桌面 Cloaked 窗口，立即拉回当前桌面。
        restoreFullscreenForeground(prevFg, prevWasFullscreen);
    }
    cleanupAfterDelivery();
    if (editPinnedCb) {
        editPinnedCb(cv::Mat{});
    }
    if (editPinnedMarkupCb) {
        editPinnedMarkupCb(false, cv::Mat{}, cv::Mat{}, {});
    }
    if (editLongCb) {
        editLongCb(cv::Mat{}, ScrollFinishAction::Cancelled, savedLongFrames);
    }
    ShortcutHintOverlay::instance().hide();
}

void CaptureOverlay::confirmSelection(CaptureCompletion completion) {
    tools3000::core::TraceId::Scope scope;
    if (m_state.state.load() == OverlayState::Idle) return;

    if (m_state.mode != OverlayMode::RecordRegion) {
        saveUserMarkupPreferences(m_state);
    }

    if (m_state.activeElement) {
        m_state.activeElement->isActive = false;
        m_state.activeElement->isEditing = false;
        m_state.activeElement = nullptr;
    }

    int x1 = std::min(m_state.dragStart.x, m_state.dragEnd.x);
    int y1 = std::min(m_state.dragStart.y, m_state.dragEnd.y);
    int x2 = std::max(m_state.dragStart.x, m_state.dragEnd.x);
    int y2 = std::max(m_state.dragStart.y, m_state.dragEnd.y);
    int w = x2 - x1;
    int h = y2 - y1;

    if (w <= 0 || h <= 0) {
        realCancel();
        return;
    }

    cv::Mat cropped;
    cv::Mat cleanBaseDelivered;
    cv::Mat sidecarCleanBase;
    std::vector<MarkupElement> updatedElements;
    std::vector<MarkupElement> sidecarElements;
    const bool collage = m_state.collage.active();
    if (collage) {
        if (m_state.collage.dragging) return;
        try {
            cropped = m_state.collage.compose(m_state.frozenScreen);
        } catch (const std::exception& ex) {
            LOG_WARN("Capture collage failed: {}", ex.what());
        }
        if (cropped.empty()) {
            m_state.collage.rejected = true;
            m_renderer.invalidate();
            return;
        }
        w = cropped.cols;
        h = cropped.rows;
    } else if (m_state.mode != OverlayMode::RecordRegion) {
        cv::Rect targetRect(x1, y1, w, h);
        const cv::Mat& activeBase = m_state.activeBaseImage();
        const POINT activeOrigin = m_state.activeBaseOrigin();
        if (m_state.modelessPinEdit && !m_state.pinEditBaseImage.empty()) {
            modeless_canvas_expand::syncModelessPreviewMarkupBase(m_state, targetRect, tools3000::core::NativeThemePalette::isEffectiveDarkMode());
            if (m_state.markup.hasInpaintElements() && InpaintAsyncRefiner::instance().waitForPendingAi(800)) {
                m_state.markup.invalidateFilterAndUnderlayCache();
            }
            updatedElements = m_state.markup.exportElements();
            const cv::Mat& cleanSrc = !m_editPinnedOriginalCleanBase.empty() ? m_editPinnedOriginalCleanBase : m_state.pinEditBaseImage;
            if (!modeless_canvas_expand::composeExpandedOutput(cleanSrc, activeOrigin, targetRect, updatedElements, cleanBaseDelivered, cropped)) {
                cleanBaseDelivered = cropOffsetMarkupBase(cleanSrc, activeOrigin, targetRect);
                cropped = (m_state.markup.elementCount() > 0) ? m_state.markup.getCompositeImage() : cleanBaseDelivered.clone();
            }
            if (!updatedElements.empty() && !cleanBaseDelivered.empty()) {
                sidecarCleanBase = cleanBaseDelivered.clone();
                sidecarElements = updatedElements;
            }
        } else {
            syncOffsetMarkupBase(activeBase, activeOrigin, targetRect, m_state.markupBaseReady, m_state.markupBaseRect, m_state.markup);
            if (m_state.markup.elementCount() > 0) {
                if (m_state.markup.hasInpaintElements() && InpaintAsyncRefiner::instance().waitForPendingAi(800)) {
                    m_state.markup.invalidateFilterAndUnderlayCache();
                }
                cropped = m_state.markup.getCompositeImage();
                sidecarCleanBase = cropOffsetMarkupBase(activeBase, activeOrigin, targetRect);
                sidecarElements = m_state.markup.exportElements();
            } else {
                cropped = cropOffsetMarkupBase(activeBase, activeOrigin, targetRect); capture_history_recall::resolveFullResIfUnedited(m_state, targetRect, cropped);
            }
            if (m_editPinnedMarkupCallback) {
                const bool unchangedCrop = (targetRect == m_editPinnedInitialRect);
                cleanBaseDelivered = (unchangedCrop && !m_editPinnedOriginalCleanBase.empty()) ? m_editPinnedOriginalCleanBase.clone() : cropOffsetMarkupBase(activeBase, activeOrigin, targetRect);
                updatedElements = sidecarElements.empty() ? m_state.markup.exportElements() : sidecarElements;
            }
        }

        const bool bakedDecorations = (m_state.beautyShell.enabled || m_state.cornerRadius > 0.5f) && !cropped.empty();
        if (m_state.beautyShell.enabled && !cropped.empty()) {
            cropped = applyBeautyShell(cropped, m_state.beautyShell); tools3000::core::StatsManager::instance().recordFeatureUsage("use_cap_beauty");
        } else if (m_state.cornerRadius > 0.5f && !cropped.empty()) {
            cropped = applyRoundedCorners(cropped, m_state.cornerRadius);
        }
        if (bakedDecorations) {
            sidecarCleanBase.release();
            sidecarElements.clear();
            if (m_editPinnedMarkupCallback) {
                cleanBaseDelivered = cropped.clone();
                updatedElements.clear();
            }
        }
    }

    const POINT offOrg = m_state.resolveLogicalOrigin(m_hwnd);
    const int offsetX = offOrg.x;
    const int offsetY = offOrg.y;
    CaptureRegion region{x1 + offsetX, y1 + offsetY, w, h, collage ? 0.0f : m_state.cornerRadius};
    if (m_editPinnedMarkupCallback) {
        m_lastEditPinnedScreenRect = region;
    }
    if (completion.sourceApp.empty()) {
        completion.sourceApp = m_state.sourceApp;
    }
    if (completion.windowTitle.empty()) {
        completion.windowTitle = m_state.sourceWindowTitle;
    }

    auto editPinnedCb = std::move(m_editPinnedCallback);
    m_editPinnedCallback = nullptr;
    auto editPinnedMarkupCb = std::move(m_editPinnedMarkupCallback);
    m_editPinnedMarkupCallback = nullptr;
    const bool editSidecarStandalone = std::exchange(m_editSidecarStandalone, false);
    m_editPinnedOriginalCleanBase.release();
    m_editPinnedInitialRect = {};
    const int savedLongFrames = m_state.longCanvas.frameCount;
    auto editLongCb = std::move(m_editLongImageCallback);
    m_editLongImageCallback = nullptr;
    auto cb = m_state.callback;
    auto rcb = m_state.recordCallback;
    auto mode = m_state.mode;

    if (!collage && !editPinnedCb && !editPinnedMarkupCb && !editLongCb && !editSidecarStandalone && !m_state.historyMode) {
        auto& regionHistory = CaptureRegionHistory::instance();
        if (regionHistory.record(RECT{
                region.x,
                region.y,
                region.x + region.width,
                region.y + region.height
            })) {
            nlohmann::json arr = nlohmann::json::array();
            for (const auto& entry : regionHistory.entries()) {
                arr.push_back({
                    {"id", entry.id},
                    {"l", entry.rect.left},
                    {"t", entry.rect.top},
                    {"r", entry.rect.right},
                    {"b", entry.rect.bottom},
                    {"name", entry.name},
                    {"pinned", entry.pinned},
                    {"updatedAt", entry.updatedAt}
                });
            }
            tools3000::core::ConfigManager::instance().set<nlohmann::json>(
                "/capture/regionHistoryItems", arr);
            tools3000::core::MessageBridge::instance().pushEvent(
                "capture:regionHistoryChanged",
                {
                    {"items", arr},
                    {"maxEntries", regionHistory.maxEntries()},
                    {"pinnedCount", regionHistory.pinnedCount()}
                });
        }
    }

    if (mode == OverlayMode::Screenshot && !editPinnedCb && !editPinnedMarkupCb &&
        !editLongCb && !m_state.historyMode && !m_state.options.onImageCaptured) {
        (void)tools3000::core::MicroGuideState::recordUse(kCaptureFirstRunGuideTipId);
    }
    // 阶段 1 (视觉退场): 立即同步隐藏覆盖层与提示窗，释放光标捕获，
    // 确保录屏首帧不被遮挡，桌面视觉即刻恢复纯净交互。
    syncCaptureTextEditingBridge(false);
    setOverlayInputIsolation(false);
    ShortcutHintOverlay::instance().hide();
    m_state.state = OverlayState::Idle;
    m_state.dragging = false;
    m_state.dragSpacePanActive = false;
    m_state.pressedToolbarButton.reset();
    m_state.isSelectingText = false;
    m_state.isDraggingToolbar = false;
    m_state.isErasingStroke = false;
    m_state.stylePopover.type = StylePopoverType::None;
    m_state.stylePopover.isDraggingSlider = false;
    m_state.sliderPopup.type = SliderPopupType::None;
    m_state.sliderPopup.isDragging = false;
    m_state.dropdownMenu.type = DropdownType::None;
    m_state.toolbarCustomizer.resetAll();
    m_state.isMarking = false;
    m_state.isManipulating = false;
    m_state.hasManipulateStartElement = false;
    m_state.isAdjustingSelection = false;
    m_state.hasSelAdjustStart = false;
    m_state.isAdjustingCornerRadius = false;
    m_state.isFadingOut = false;
    ReleaseCapture();
    SetCursor(LoadCursor(nullptr, IDC_ARROW));

    HWND prevFg = std::exchange(m_prevForegroundHwnd, nullptr);
    const bool prevWasFullscreen = std::exchange(m_prevForegroundWasFullscreen, false);

    const bool shouldRestoreForeground =
        !editPinnedCb && !editPinnedMarkupCb && !editLongCb &&
        completion.action != CaptureCompletionAction::SaveAs &&
        completion.action != CaptureCompletionAction::Pin;

    auto visualReleased = std::make_shared<bool>(false);
    auto releaseVisualAndFocus = [this, visualReleased, shouldRestoreForeground, prevFg, prevWasFullscreen]() {
        if (*visualReleased) return;
        *visualReleased = true;
        if (shouldRestoreForeground) {
            restoreFullscreenForeground(prevFg, prevWasFullscreen);
        }
        showOrHideSecondaryWindows(false);
        if (m_hwnd) {
            tools3000::core::accessibility::hideOverlay(m_hwnd);
            ShowWindow(m_hwnd, SW_HIDE);
        }
        if (shouldRestoreForeground) {
            restoreFullscreenForeground(prevFg, prevWasFullscreen);
        }
    };

    // 常规确认/复制/快捷保存（非录屏/另存为/贴图/二次编辑）将「藏窗还焦点」回调交给交付管线：
    // 交付管线优先在归还前台焦点前毫秒级完成剪贴板写入，随后立即隐藏覆盖层并还焦点，最后再落盘与记历史，
    // 物理消除「遮罩刚消失用户立刻 Ctrl+V 却还没写入剪贴板」的时间窗竞态！
    const bool deferHideUntilClipboardReady =
        (mode != OverlayMode::RecordRegion) &&
        !editPinnedCb && !editPinnedMarkupCb && !editLongCb &&
        static_cast<bool>(cb) &&
        completion.action != CaptureCompletionAction::SaveAs &&
        completion.action != CaptureCompletionAction::Pin;

    if (deferHideUntilClipboardReady) {
        completion.onReadyToHideOverlay = releaseVisualAndFocus;
    } else {
        releaseVisualAndFocus();
    }

    // 阶段 2 & 3 (资源清理与业务交付):
    // - 录屏选区模式：先销毁选区覆盖层并跳过 trimWorkingSet（防止热启动瞬间缺页抖动吞噬倒计时动画），随后立即启动录屏与 60FPS 倒计时圆盘；
    // - 常规截图模式：先写剪贴板 -> 立即藏窗还焦点 -> 落盘与记历史 -> 销毁覆盖层并修剪工作集。
    if (mode == OverlayMode::RecordRegion) {
        const RecordSetupOptions recordSetupSnapshot = m_state.recordSetup;
        cropped.release();
        cleanBaseDelivered.release();
        sidecarCleanBase.release();
        cleanupAfterDelivery(false);
        if (rcb) rcb(region, recordSetupSnapshot);
    } else {
        if (editSidecarStandalone && completion.action == CaptureCompletionAction::Default) {
            auto& cfg = tools3000::core::ConfigManager::instance();
            if (!cfg.get<bool>("/capture/copyToClipboard", true) && !cfg.get<bool>("/capture/saveToFile", true)) {
                completion.action = CaptureCompletionAction::Copy;
            }
        }
        const bool standalonePinRequest = editSidecarStandalone && completion.action == CaptureCompletionAction::Pin;
        if (!editPinnedCb && !editPinnedMarkupCb && !editLongCb && !standalonePinRequest) {
            if (!sidecarCleanBase.empty()) {
                bool unusedReplace = false;
                completion.baseGroupKey = MarkupSidecarStore::resolveBaseGroupKey(sidecarCleanBase, sidecarElements, unusedReplace);
                completion.sidecarCleanBase = sidecarCleanBase;
                completion.sidecarElements = sidecarElements;
            }
            if (cb) cb(region, cropped, completion);
        }
        // 幂等兜底：无论交付回调走了哪条分支，确保覆盖层与焦点必已释放
        releaseVisualAndFocus();
        if (standalonePinRequest && !cropped.empty()) {
            if (tools3000::core::ConfigManager::instance().get<bool>("/capture/copyToClipboard", true)) {
                const cv::Mat exported = WatermarkRenderer::applyGlobalCaptureWatermarkIfEnabled(cropped);
                const cv::Mat& clipImg = exported.empty() ? cropped : exported;
                bool replaceSameBase = false;
                const std::string baseKey = MarkupSidecarStore::resolveBaseGroupKey(sidecarCleanBase, sidecarElements, replaceSameBase);
                (void)ScreenCapture::instance().copyToClipboard(clipImg, L"", nullptr, 0, 0, nullptr, baseKey, replaceSameBase);
                (void)MarkupSidecarStore::saveSidecarAndPruneIfReplaceBase(clipImg, sidecarCleanBase, sidecarElements, replaceSameBase);
            }
            const int padX = (cropped.cols > region.width && region.width > 0) ? (cropped.cols - region.width) / 2 : 0;
            const int padY = (cropped.rows > region.height && region.height > 0) ? (cropped.rows - region.height) / 2 : 0;
            const POINT spawnPos = PinWindow::calculateSmartSpawnPosition(cropped.cols, cropped.rows, nullptr, &region, padX, padY);
            const bool baked = (m_state.beautyShell.enabled || m_state.cornerRadius > 0.5f);
            PinWindow::create(cropped, spawnPos.x, spawnPos.y, 0.0f, {}, baked ? cropped : cleanBaseDelivered, baked ? std::vector<MarkupElement>{} : updatedElements);
        }
        if (editPinnedCb && !cropped.empty()) {
            editPinnedCb(cropped);
        }
        if (editPinnedMarkupCb && !cropped.empty()) {
            editPinnedMarkupCb(true, cleanBaseDelivered, cropped, std::move(updatedElements));
        }
        if ((editPinnedCb || editPinnedMarkupCb) && !cropped.empty()) {
            auto& cfg = tools3000::core::ConfigManager::instance();
            const bool wantCopy = (completion.action == CaptureCompletionAction::Copy) ||
                (completion.action == CaptureCompletionAction::Default && cfg.get<bool>("/capture/copyToClipboard", true));
            const bool wantSave = (completion.action == CaptureCompletionAction::QuickSave) ||
                (completion.action == CaptureCompletionAction::SaveAs && !completion.filePath.empty());
            if (wantCopy || wantSave) {
                const cv::Mat wmOut = WatermarkRenderer::applyGlobalCaptureWatermarkIfEnabled(cropped);
                const cv::Mat& exported = wmOut.empty() ? cropped : wmOut;
                bool replaceSameBase = false;
                const std::string baseKey = MarkupSidecarStore::resolveBaseGroupKey(sidecarCleanBase, sidecarElements, replaceSameBase);
                if (wantCopy) {
                    const bool copied = ScreenCapture::instance().copyToClipboard(exported, L"", nullptr, 0, 0, nullptr, baseKey, replaceSameBase);
                    if (completion.action == CaptureCompletionAction::Copy) {
                        const bool isZh = tools3000::core::isUiLanguageChinese();
                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                            copied ? tools3000::core::trWCstrFor(isZh, L"已复制编辑后的贴图到剪贴板", L"Copied edited pin to clipboard")
                                   : tools3000::core::trWCstrFor(isZh, L"复制到剪贴板失败", L"Failed to copy to clipboard")});
                    }
                }
                if (wantSave) {
                    const std::string fmtStr = cfg.get<std::string>("/capture/format", "png");
                    ImageFormat cfgFmt = ImageFormat::PNG;
                    if (fmtStr == "jpg" || fmtStr == "jpeg") cfgFmt = ImageFormat::JPEG;
                    else if (fmtStr == "webp") cfgFmt = ImageFormat::WebP;
                    else if (fmtStr == "bmp") cfgFmt = ImageFormat::BMP;
                    const int cfgQuality = std::clamp(cfg.get<int>("/capture/quality", 90), 1, 100);
                    const bool isExplicitSave = (completion.action == CaptureCompletionAction::SaveAs && !completion.filePath.empty());
                    const std::string savedPath = ScreenCapture::instance().saveCapturedImage(
                        exported, isExplicitSave ? completion.format : cfgFmt, cfgQuality,
                        isExplicitSave ? completion.filePath : std::string{}, /*applyGlobalWatermark=*/false);
                    const bool isZh = tools3000::core::isUiLanguageChinese();
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                        savedPath.empty() ? tools3000::core::trWCstrFor(isZh, L"截图保存失败", L"Failed to save screenshot")
                                          : tools3000::core::trWCstrFor(isZh, L"截图已保存", L"Screenshot saved")});
                }
                (void)MarkupSidecarStore::saveSidecarAndPruneIfReplaceBase(exported, sidecarCleanBase, sidecarElements, replaceSameBase);
            }
        }
        if (editLongCb) {
            ScrollFinishAction finishAct = ScrollFinishAction::Confirm;
            switch (completion.action) {
                case CaptureCompletionAction::Copy:      finishAct = ScrollFinishAction::Copy; break;
                case CaptureCompletionAction::Pin:       finishAct = ScrollFinishAction::Pin; break;
                case CaptureCompletionAction::SaveAs:    finishAct = ScrollFinishAction::SaveAs; break;
                case CaptureCompletionAction::QuickSave: finishAct = ScrollFinishAction::QuickSave; break;
                case CaptureCompletionAction::Default:
                default:                                 finishAct = ScrollFinishAction::Confirm; break;
            }
            editLongCb(cropped, finishAct, savedLongFrames);
        }
        // 先彻底释放局部全尺寸 cv::Mat 缓冲，再执行窗口销毁、堆紧缩与工作集修剪（杜绝先修剪后析构的时序倒置）
        cropped.release();
        cleanBaseDelivered.release();
        sidecarCleanBase.release();
        updatedElements.clear();
        updatedElements.shrink_to_fit();
        sidecarElements.clear();
        sidecarElements.shrink_to_fit();
        cleanupAfterDelivery(true);
    }
    if (mode != OverlayMode::RecordRegion) {
        ShortcutHintOverlay::instance().hide();
    }
}

LRESULT CALLBACK CaptureOverlay::staticWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    CaptureOverlay* self = nullptr;
    if (msg == WM_NCCREATE) {
        auto createStruct = reinterpret_cast<CREATESTRUCT*>(lParam);
        self = reinterpret_cast<CaptureOverlay*>(createStruct->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    } else {
        self = reinterpret_cast<CaptureOverlay*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    }

    if (self) {
        try {
            if (msg == WM_ERASEBKGND) return 1;
            if ((msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN || msg == WM_KEYUP || msg == WM_SYSKEYUP) &&
                wParam == VK_ESCAPE &&
                CaptureOverlayFocusPolicy::shouldSuppressSyntheticEscape(
                    GetTickCount64(), self->m_suppressSyntheticEscUntilTick)) return 0;
            if (msg == WM_MOUSEACTIVATE) {
                if (self->m_state.hoverMenu.modalDialogActive) return MA_NOACTIVATEANDEAT;
                if (hwnd != self->m_hwnd && self->m_hwnd && IsWindow(self->m_hwnd)) {
                    // 副屏视口点击时保持主宿主窗口的键盘焦点与 IME 不丢，同时确保当前副屏视口稳居顶层 (#502)
                    SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    if (GetForegroundWindow() != self->m_hwnd) self->claimOverlayForeground(/*allowShellDismissBoost=*/false);
                    SetFocus(self->m_hwnd);
                    return MA_NOACTIVATE;
                }
                self->claimOverlayForeground(/*allowShellDismissBoost=*/false);
                SetFocus(hwnd);
                return MA_ACTIVATE;
            }
            if (msg == WM_ACTIVATE && hwnd == self->m_hwnd && self->m_state.state.load() != OverlayState::Idle) {
                if (LOWORD(wParam) != WA_INACTIVE) {
                    self->stopFocusRetryTimer();
                    if (self->m_state.modelessPinEdit) self->setOverlayInputIsolation(true);
                    SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    self->syncSecondaryWindowsTopmost();
                } else {
                    self->m_state.shiftTapCandidate = false;
                    if (self->m_state.modelessPinEdit) {
                        self->setOverlayInputIsolation(false);
                    } else {
                        const HWND other = reinterpret_cast<HWND>(lParam);
                        const bool owned = other && (self->isOwnedOverlayHwnd(other) || GetWindow(other, GW_OWNER) == hwnd);
                        const bool textEditing = self->m_state.activeElement &&
                            self->m_state.activeElement->tool == MarkupTool::Text && self->m_state.activeElement->isEditing;
                        if (CaptureOverlayFocusPolicy::shouldReclaimModalFocusOnDeactivate({
                                true, false, self->m_state.hoverMenu.modalDialogActive, bindings::editing(), textEditing, owned})) {
                            self->m_shellDismissEscapeSent = true;
                            self->m_focusRetryCount = 0;
                            SetTimer(hwnd, CaptureOverlayFocusPolicy::kFocusRetryTimerId, CaptureOverlayFocusPolicy::kFocusRetryIntervalMs, nullptr);
                        }
                    }
                }
            }
            if (msg == CaptureRenderer::kLayeredPresentMsg) {
                self->m_renderer.clearLayeredPresentPosted();
                if (self->m_state.state.load() != OverlayState::Idle && self->m_renderer.isLayeredPerPixelAlpha()) self->m_renderer.render(self->m_state);
                return 0;
            }
            if (msg == WM_TIMER && wParam == CaptureRenderer::kFramePacingTimerId) {
                if (hwnd == self->m_hwnd) self->m_renderer.flushPendingPacedRender(self->m_state);
                return 0;
            }
            if (msg == WM_TIMER && wParam == CaptureOverlayFocusPolicy::kFocusRetryTimerId) {
                const HWND curFg = GetForegroundWindow();
                const bool ownedOther = curFg && curFg != hwnd && (self->isOwnedOverlayHwnd(curFg) || GetWindow(curFg, GW_OWNER) == hwnd);
                const bool textEditing = self->m_state.activeElement &&
                    self->m_state.activeElement->tool == MarkupTool::Text && self->m_state.activeElement->isEditing;
                if (self->m_state.state.load() == OverlayState::Idle || self->m_state.hoverMenu.modalDialogActive ||
                    bindings::editing() || textEditing || ownedOther) {
                    self->stopFocusRetryTimer();
                    return 0;
                }
                ++self->m_focusRetryCount;
                const bool claimed = self->claimOverlayForeground(/*allowShellDismissBoost=*/true);
                if (claimed) {
                    SetActiveWindow(self->m_hwnd ? self->m_hwnd : hwnd);
                    SetFocus(self->m_hwnd ? self->m_hwnd : hwnd);
                    self->stopFocusRetryTimer();
                } else if (!CaptureOverlayFocusPolicy::shouldScheduleFocusRetry(claimed, self->m_focusRetryCount)) {
                    self->stopFocusRetryTimer();
                    LOG_WARN("CaptureOverlay foreground claim did not settle after retries");
                }
                return 0;
            }
            if (msg == WM_CLOSE) {
                self->realCancel();
                return 0;
            }
            if (msg == WM_ACCESSIBILITY_INVOKE_TOOLBAR) {
                self->m_input.invokeToolbarButton(static_cast<std::size_t>(wParam));
                return 0;
            }
            if (msg == WM_INPAINT_REFINE_READY) {
                if (self->m_state.state.load() != OverlayState::Idle && !self->m_state.isManipulating) {
                    self->m_state.markup.invalidateFilterAndUnderlayCache();
                    self->m_renderer.markMarkupDirty();
                    self->m_renderer.invalidate(true);
                }
                return 0;
            }
            if (msg == WM_GETOBJECT) {
                return tools3000::core::accessibility::respondToOverlayUiaGetObject(
                    hwnd, wParam, lParam,
                    {L"Tools3000.CaptureOverlay",
                     L"Screenshot selection and annotation. Enter confirms. Escape cancels.",
                     tools3000::core::accessibility::OverlayUiaRole::Pane, true},
                     toolbarUiaActions(hwnd, self->m_state));
            }
            if (msg == WM_NCDESTROY) {
                if (hwnd != self->m_hwnd) {
                    std::erase(self->m_secondaryHwnds, hwnd);
                    return DefWindowProcW(hwnd, msg, wParam, lParam);
                }
                self->stopFocusRetryTimer();
                self->m_input.resetImeState();
                self->m_hwnd = nullptr;
                self->syncCaptureTextEditingBridge(false);
                self->setOverlayInputIsolation(false);
                if (self->m_state.state.load() != OverlayState::Idle) {
                    self->m_state.state = OverlayState::Idle;
                    ShortcutHintOverlay::instance().hide();
                }
                tools3000::core::accessibility::disconnectOverlayUiaProvider(hwnd);
            }
            if (msg == kCapturePaletteReady) {
                self->m_renderer.markAllViewportsDirty();
                self->m_renderer.invalidate(true);
                return 0;
            }
            if (msg == WM_THEMECHANGED) self->m_renderer.invalidateDisplayPalette();
            if (msg == WM_DISPLAYCHANGE || msg == WM_SETTINGCHANGE || msg == WM_DPICHANGED) {
                self->m_renderer.invalidateDisplayPalette();
                self->m_state.toolbarCustomizer.resetAll();
                self->refreshMonitorCanvasRects();
                self->m_state.hasLockedToolbarAnchor = false;
                self->m_state.toolbarLayoutValid = false;
                if (msg == WM_DISPLAYCHANGE) return 0;
            }
            if (msg == WM_PAINT) {
                if (self->m_state.state.load() != OverlayState::Idle) {
                    HWND onlyVp = (hwnd != self->m_hwnd) ? hwnd : nullptr;
                    self->m_renderer.render(self->m_state, onlyVp);
                }
                ValidateRect(hwnd, nullptr);
                return 0;
            }

            // Per-Monitor 多窗口输入归一 (#502)：
            // 1. 仅将交互输入/键盘/IME/主窗定时器消息归一路由给唯一状态机 m_input；
            //    WM_NCHITTEST / WM_NCCREATE / WM_CREATE / WM_NCCALCSIZE / WM_WINDOWPOS* / WM_SHOWWINDOW 等
            //    非客户区与生命周期消息必须使用真实的 hwnd 直走 DefWindowProcW(hwnd, ...)，
            //    严禁将副屏的 WM_NCHITTEST 转发给主屏导致 DefWindowProcW(primaryHwnd) 误返 HTNOWHERE 锁死跨屏截图！
            // 2. 若在任一物理屏收到高频 WM_MOUSEMOVE，在原始触发窗口 hwnd 上先做 32 条保序合并；
            // 3. 将所有携带视口客户端坐标的鼠标消息无损平移为统一逻辑画布坐标，交由唯一状态机 m_input 处理。
            const bool isPrimaryHost = (!self->m_hwnd || hwnd == self->m_hwnd);
            if (!multi_monitor_policy::shouldRouteMessageToPrimaryInput(msg, isPrimaryHost)) {
                return DefWindowProcW(hwnd, msg, wParam, lParam);
            }
            LPARAM forwardedLParam = lParam;
            const bool isClientMouseMsg = multi_monitor_policy::isViewportClientMouseMessage(msg);
            if (isClientMouseMsg) {
                if (msg == WM_MOUSEMOVE &&
                    CaptureToolbarPressState::canCoalesceMouseMove(
                        self->m_state.isMarking && self->m_state.currentTool == MarkupTool::Pen,
                        self->m_state.pressedToolbarButton.active)) {
                    MSG nextMouse{}, coalesced{};
                    for (int drained = 0; drained < 32 &&
                         PeekMessageW(&nextMouse, hwnd, WM_MOUSEFIRST, WM_MOUSELAST, PM_NOREMOVE) &&
                         CaptureToolbarPressState::shouldAbsorbNextMouseMessage(nextMouse.message) &&
                         PeekMessageW(&coalesced, hwnd, WM_MOUSEMOVE, WM_MOUSEMOVE, PM_REMOVE); ++drained) {
                        wParam = coalesced.wParam;
                        forwardedLParam = coalesced.lParam;
                    }
                }
                if (const auto* vp = self->findViewportSpecByHwnd(hwnd);
                    vp && (vp->logicalOffsetX != 0 || vp->logicalOffsetY != 0)) {
                    const POINT logicalPt = multi_monitor_policy::translateViewportClientToLogical(
                        POINT{GET_X_LPARAM(forwardedLParam), GET_Y_LPARAM(forwardedLParam)}, *vp);
                    forwardedLParam = MAKELPARAM(
                        static_cast<short>(std::clamp<LONG>(logicalPt.x, -32768L, 32767L)),
                        static_cast<short>(std::clamp<LONG>(logicalPt.y, -32768L, 32767L)));
                }
            }
            HWND primaryHwnd = (self->m_hwnd && IsWindow(self->m_hwnd)) ? self->m_hwnd : hwnd;
            return self->m_input.handleMessage(primaryHwnd, msg, wParam, forwardedLParam);
        } catch (const std::exception& ex) {
            LOG_ERROR("CaptureOverlay::staticWndProc caught unhandled exception (msg={}): {}", msg, ex.what());
            if (auto lg = tools3000::core::Logger::instance()) lg->flush();
            if (msg == WM_PAINT) {
                ValidateRect(hwnd, nullptr);
            }
            try { self->realCancel(); } catch (...) {}
            return 0;
        } catch (...) {
            LOG_ERROR("CaptureOverlay::staticWndProc caught unknown exception (msg={})", msg);
            if (auto lg = tools3000::core::Logger::instance()) lg->flush();
            if (msg == WM_PAINT) {
                ValidateRect(hwnd, nullptr);
            }
            try { self->realCancel(); } catch (...) {}
            return 0;
        }
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

} // namespace tools3000::capture
