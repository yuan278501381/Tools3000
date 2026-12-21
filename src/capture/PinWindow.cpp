// ─────────────────────────────────────────────────────────────────────────────
// PinWindow.cpp — 贴图窗口实现
//
// 功能:
//   - 截图后按 "钉住" 将截图贴在屏幕上
//   - 左键拖拽移动, 滚轮缩放, 双击关闭
//   - 支持透明度调节 (右键菜单)
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/PinWindow.h"
#include "capture/PinFoldThumbnailPolicy.h"
#include "capture/PinRecycleBin.h"
#include "capture/PinGifDecoder.h"
#include "capture/PinOleDragDrop.h"
#include "capture/PinZoomStage.h"
#include "capture/PinZoomPolicy.h"
#include "core/i18n/UiI18n.h"
#include "capture/PinWindowInternal.h"
#include "capture/CaptureFilenameTemplate.h"
#include "capture/WatermarkRenderer.h"
#include "capture/ScreenCapture.h"
#include "capture/ClipboardUtils.h"
#include "capture/CaptureOverlay.h"
#include "capture/CollageEditorWindow.h"
#include "capture/CaptureVectorIcons.h"
#include "capture/FloatingGlassBar.h"
#include "capture/TextAnnotationHelper.h"
#include "capture/TextReplaceEngine.h"
#include "capture/CaptureHistory.h"
#include "core/utils/DxgiMemoryTrim.h"
#include "core/utils/SystemResourceProfile.h"
#include <imm.h>
#include "capture/PinSpawnCalculator.h"
#include "capture/PinPasteCoordinator.h"
#include "capture/PinInputController.h"
#include "capture/PinGroupManager.h"
#include "capture/PinGroupBarOverlay.h"
#include "capture/PinContextMenu.h"
#include "capture/PinFloatingBarWindow.h"
#include "capture/PinNotePopup.h"
#include "capture/PinNoteCaptionWindow.h"
#include "capture/PinFileNamingPolicy.h"
#include "capture/PinBorderChromeWindow.h"
#include "core/events/EventBus.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/config/ConfigManager.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/WinUtils.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/utils/TraceId.h"
#include "ocr/OcrEngine.h"
#include "ocr/OcrTableReconstructor.h"
#include "ocr/OcrResultWindow.h"

#include <opencv2/imgcodecs.hpp>
#include <opencv2/imgproc.hpp>
#include <algorithm>
#include <cmath>
#include <cstring>
#include <cwctype>
#include <filesystem>
#include <fstream>
#include <string>
#include <utility>
#include <vector>
#include <d2d1_1.h>
#include <dwmapi.h>
#include <shellapi.h>
#include <shobjidl.h>
#include <windowsx.h>

namespace tools3000::capture {

using namespace Microsoft::WRL;
using namespace pin_detail;

static constexpr const wchar_t* PIN_CLASS = pin_detail::kPinWindowClass;

// 静态成员
std::vector<std::shared_ptr<PinWindow>> PinWindow::s_instances;
bool PinWindow::s_classRegistered = false;
bool PinWindow::s_allHidden = false;
int PinWindow::s_activeGroupFilter = PinGroupConstants::kFilterAllGroups;
std::array<bool, PinGroupConstants::kMaxGroupId + 1> PinWindow::s_createdGroups{};

namespace pin_detail {
std::atomic<bool> s_ocrShuttingDown{false};
std::atomic<uint32_t> s_globalActiveOcrWorkers{0};
} // namespace pin_detail

namespace {
std::atomic<uint64_t> s_nextPinInstanceId{1};
std::atomic<uint64_t> s_hotPixelBudgetOverrideBytes{0};
std::atomic<bool> s_globalShowShadow{true};

uint64_t effectiveHotPixelBudgetBytes() noexcept {
    const uint64_t overrideVal = s_hotPixelBudgetOverrideBytes.load(std::memory_order_acquire);
    return (overrideVal > 0)
        ? overrideVal
        : tools3000::core::currentAdaptiveResourceBudgets().pinHotPixelBudgetBytes;
}

bool launchGifPinViaDispatcher(const std::wstring& gifPath) {
    return PinWindow::createFromGifFile(gifPath) != nullptr;
}

struct PinGifLauncherAutoRegistrar {
    PinGifLauncherAutoRegistrar() noexcept {
        PinGifLauncher::registerHandler(&launchGifPinViaDispatcher);
    }
    ~PinGifLauncherAutoRegistrar() noexcept {
        PinGifLauncher::registerHandler(nullptr);
    }
} s_pinGifLauncherAutoRegistrar;

POINT healRestoredPinPosition(int x, int y, int winW, int winH) noexcept {
    const int safeW = (std::max)(16, winW);
    const int safeH = (std::max)(16, winH);
    const POINT center{x + safeW / 2, y + safeH / 2};
    HMONITOR mon = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
    const RECT work = tools3000::core::dpi::workArea(mon);
    const int workW = (std::max)(1, static_cast<int>(work.right - work.left));
    const int workH = (std::max)(1, static_cast<int>(work.bottom - work.top));

    const RECT targetRc{x, y, x + safeW, y + safeH};
    RECT inter{};
    const int minVisibleW = (std::min)(48, safeW);
    const int minVisibleH = (std::min)(48, safeH);
    if (IntersectRect(&inter, &targetRc, &work) &&
        (inter.right - inter.left) >= minVisibleW &&
        (inter.bottom - inter.top) >= minVisibleH) {
        return POINT{x, y};
    }

    int healedX = x;
    int healedY = y;
    if (safeW >= workW) {
        healedX = work.left;
    } else {
        healedX = std::clamp(x, static_cast<int>(work.left), static_cast<int>(work.right) - safeW);
    }
    if (safeH >= workH) {
        healedY = work.top;
    } else {
        healedY = std::clamp(y, static_cast<int>(work.top), static_cast<int>(work.bottom) - safeH);
    }
    return POINT{healedX, healedY};
}
} // namespace

void PinWindow::resetModuleShutdown() noexcept {
    s_ocrShuttingDown.store(false, std::memory_order_release);
    PinOcrScheduler::instance().resetShutdownGate();
    PinGifLauncher::registerHandler(&launchGifPinViaDispatcher);
}

void PinWindow::beginModuleShutdown() noexcept {
    s_ocrShuttingDown.store(true, std::memory_order_release);
    PinGifLauncher::registerHandler(nullptr);
    PinFloatingBarWindow::instance().setCursorRestRescueCallback(nullptr);
}

void PinWindow::notifyCursorRestOnHwnd(HWND targetHwnd) {
    if (!targetHwnd || !IsWindow(targetHwnd) || !IsWindowVisible(targetHwnd)) {
        return;
    }
    std::shared_ptr<PinWindow> target;
    for (const auto& pin : s_instances) {
        if (pin && pin->isAlive() && pin->m_hwnd == targetHwnd) {
            target = pin;
            break;
        }
    }
    if (!target || target->m_folded || target->m_clickThrough ||
        target->m_isDragging || target->m_resizeDrag.active() ||
        target->m_isSelectingText || target->m_editingTextReplaceIdx >= 0) {
        return;
    }
    if (PinFloatingBarWindow::instance().isVisibleFor(targetHwnd)) {
        return;
    }
    if (!target->m_trackingMouseLeave) {
        TRACKMOUSEEVENT tme{sizeof(TRACKMOUSEEVENT), TME_LEAVE, targetHwnd, HOVER_DEFAULT};
        if (TrackMouseEvent(&tme)) {
            target->m_trackingMouseLeave = true;
        }
    }
    target->m_isHovering = true;
    target->m_hoverTime = GetTickCount64();
    target->m_lastInteractionTick = target->m_hoverTime;
    target->m_hoverAlpha = (std::max)(target->m_hoverAlpha, 0.25f);
    SetTimer(targetHwnd, 1, 16, nullptr);
    target->render();
}

uint32_t PinWindow::globalActiveOcrWorkerCount() noexcept {
    return s_globalActiveOcrWorkers.load(std::memory_order_acquire);
}

bool PinWindow::waitForPendingOcrWorkers(uint32_t timeoutMs) noexcept {
    (void)PinOcrScheduler::instance().shutdownAndDrain(timeoutMs);
    const ULONGLONG deadline = GetTickCount64() + static_cast<ULONGLONG>(timeoutMs);
    while (s_globalActiveOcrWorkers.load(std::memory_order_acquire) > 0) {
        MSG msg{};
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE)) {
        }
        if (GetTickCount64() >= deadline) {
            return s_globalActiveOcrWorkers.load(std::memory_order_acquire) == 0;
        }
        Sleep(2);
    }
    return true;
}

// ─────────────────────────────────────────────────────────────────────────────
// 冷热分级无损压缩池与全局 256MB 热像素预算治理
// ─────────────────────────────────────────────────────────────────────────────

void PinWindow::setHotPixelBudgetForTest(uint64_t budgetBytes) noexcept {
    s_hotPixelBudgetOverrideBytes.store(budgetBytes, std::memory_order_release);
}

bool PinWindow::isCpuImageColdCompressed() const noexcept {
    std::lock_guard<std::mutex> lock(m_imageVaultMutex);
    return m_sourceImage.empty() && m_sourceVault.isColdCompressed();
}

uint64_t PinWindow::currentHotCpuImageBytes() const noexcept {
    std::lock_guard<std::mutex> lock(m_imageVaultMutex);
    uint64_t total = 0;
    if (!m_sourceImage.empty()) {
        total += static_cast<uint64_t>(m_sourceImage.step[0]) * static_cast<uint64_t>(m_sourceImage.rows);
    }
    if (!m_cleanBaseImage.empty() && m_cleanBaseImage.data != m_sourceImage.data) {
        total += static_cast<uint64_t>(m_cleanBaseImage.step[0]) * static_cast<uint64_t>(m_cleanBaseImage.rows);
    }
    if (!m_translatedImage.empty()) {
        total += static_cast<uint64_t>(m_translatedImage.step[0]) * static_cast<uint64_t>(m_translatedImage.rows);
    }
    if (!m_colorBackup.empty()) {
        total += static_cast<uint64_t>(m_colorBackup.step[0]) * static_cast<uint64_t>(m_colorBackup.rows);
    }
    return total;
}

uint64_t PinWindow::currentCompressedCpuBytes() const noexcept {
    std::lock_guard<std::mutex> lock(m_imageVaultMutex);
    return m_sourceVault.compressedBytes() +
           m_cleanBaseVault.compressedBytes() +
           m_translatedVault.compressedBytes();
}

void PinWindow::ensureImagesMaterialized() const noexcept {
    std::lock_guard<std::mutex> lock(m_imageVaultMutex);
    m_lastInteractionTick = GetTickCount64();
    if (m_sourceImage.empty() && m_sourceVault.isColdCompressed()) {
        const cv::Mat& restored = m_sourceVault.materializeHot();
        if (!restored.empty()) {
            m_sourceImage = restored;
            m_sourceVault.clear();
        }
    }
    if (m_cleanBaseImage.empty()) {
        if (m_vaultSharesCleanWithSource && !m_sourceImage.empty()) {
            m_cleanBaseImage = m_sourceImage;
            m_vaultSharesCleanWithSource = false;
        } else if (m_cleanBaseVault.isColdCompressed()) {
            const cv::Mat& restoredClean = m_cleanBaseVault.materializeHot();
            if (!restoredClean.empty()) {
                m_cleanBaseImage = restoredClean;
                m_cleanBaseVault.clear();
            }
        }
    }
    if (m_translatedImage.empty() && m_translatedVault.isColdCompressed()) {
        const cv::Mat& restoredTrans = m_translatedVault.materializeHot();
        if (!restoredTrans.empty()) {
            m_translatedImage = restoredTrans;
            m_translatedVault.clear();
        }
    }
}

bool PinWindow::compressCpuImagesToCold() {
    if (!isAlive() || m_isDragging || m_zoomAnimating ||
        m_editingTextReplaceIdx >= 0 || m_grayscale ||
        isTranslationInFlight() || (isAnimatedGif() && !m_folded)) {
        return false;
    }

    std::lock_guard<std::mutex> lock(m_imageVaultMutex);
    if (m_sourceImage.empty()) {
        return m_sourceVault.isColdCompressed();
    }
    const uint64_t srcBytes = static_cast<uint64_t>(m_sourceImage.step[0]) * static_cast<uint64_t>(m_sourceImage.rows);
    if (srcBytes < 256ULL * 1024ULL) {
        return false;
    }

    const bool sharedClean = (!m_cleanBaseImage.empty() && m_cleanBaseImage.data == m_sourceImage.data);
    m_sourceVault.assignHot(m_sourceImage);
    if (m_sourceVault.compressToCold() == 0 && !m_sourceVault.isColdCompressed()) {
        m_sourceVault.clear();
        return false;
    }
    m_sourceImage.release();
    m_vaultSharesCleanWithSource = sharedClean;

    if (sharedClean) {
        m_cleanBaseImage.release();
        m_cleanBaseVault.clear();
    } else if (!m_cleanBaseImage.empty()) {
        m_cleanBaseVault.assignHot(m_cleanBaseImage);
        if (m_cleanBaseVault.compressToCold() > 0 || m_cleanBaseVault.isColdCompressed()) {
            m_cleanBaseImage.release();
        } else {
            m_cleanBaseVault.clear();
        }
    }

    if (!m_translatedImage.empty()) {
        m_translatedVault.assignHot(m_translatedImage);
        if (m_translatedVault.compressToCold() > 0 || m_translatedVault.isColdCompressed()) {
            m_translatedImage.release();
        } else {
            m_translatedVault.clear();
        }
    }
    return true;
}

void PinWindow::enterHiddenDormantState() {
    m_trackingMouseLeave = false;
    stopGifAnimTimer();
    if (m_hwnd) {
        KillTimer(m_hwnd, kTimerIdColorToast);
        PinFloatingBarWindow::instance().hideIfOwnedBy(m_hwnd);
        PinNoteCaptionWindow::instance().hideIfOwnedBy(m_hwnd);
        PinBorderChromeWindow::instance().hideIfOwnedBy(m_hwnd);
    }
    stopZoomAnimation(false);
    m_bitmap.Reset();
    m_foldPreviewBitmap.Reset();
    m_bitmapTiles.clear();
    m_uploadedBitmapWidth = 0;
    m_uploadedBitmapHeight = 0;
    tools3000::core::gpu::trimD2DRenderTargetResources(m_renderTarget.Get());
    resetRenderTargets();
    (void)compressCpuImagesToCold();
}

uint64_t PinWindow::totalHotCpuImageBytesAcrossAllPins() noexcept {
    uint64_t sum = 0;
    for (const auto& pin : s_instances) {
        if (pin && pin->isAlive()) {
            sum += pin->currentHotCpuImageBytes();
        }
    }
    return sum;
}

void PinWindow::enforceGlobalPinMemoryBudget(const PinWindow* protectedPin, uint64_t customBudgetBytes) {
    const uint64_t budget = (customBudgetBytes > 0) ? customBudgetBytes : effectiveHotPixelBudgetBytes();
    uint64_t currentTotal = totalHotCpuImageBytesAcrossAllPins();
    if (currentTotal <= budget) {
        return;
    }

    std::vector<std::shared_ptr<PinWindow>> candidates;
    candidates.reserve(s_instances.size());
    for (const auto& pin : s_instances) {
        if (!pin || !pin->isAlive() || pin.get() == protectedPin) continue;
        if (pin->m_isHovering || pin->m_isDragging || pin->m_editingTextReplaceIdx >= 0) continue;
        if (pin->currentHotCpuImageBytes() < 256ULL * 1024ULL) continue;
        candidates.push_back(pin);
    }

    std::sort(candidates.begin(), candidates.end(),
              [](const std::shared_ptr<PinWindow>& a, const std::shared_ptr<PinWindow>& b) {
                  return a->m_lastInteractionTick < b->m_lastInteractionTick;
              });

    for (auto& victim : candidates) {
        if (currentTotal <= budget) break;
        const uint64_t before = victim->currentHotCpuImageBytes();
        if (victim->compressCpuImagesToCold()) {
            const uint64_t after = victim->currentHotCpuImageBytes();
            if (before > after) {
                currentTotal -= (before - after);
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 创建 / 销毁
// ─────────────────────────────────────────────────────────────────────────────

std::shared_ptr<PinWindow> PinWindow::create(const cv::Mat& image, int x, int y,
                                             float cardCornerRadius,
                                             std::wstring sourceText,
                                             const cv::Mat& cleanBaseImage,
                                             std::vector<MarkupElement> markupElements,
                                             bool autoStartLiveOcr,
                                             std::vector<PinOcrBlock> precomputedTextBlocks,
                                             float initialScale) {
    if (image.empty()) return nullptr;

    auto pin = std::shared_ptr<PinWindow>(new PinWindow());
    pin->m_pinInstanceId = s_nextPinInstanceId.fetch_add(1, std::memory_order_relaxed);
    pin->m_lastInteractionTick = GetTickCount64();
    pin->m_origWidth = image.cols;
    pin->m_origHeight = image.rows;
    const float safeInitialScale = std::clamp(initialScale, 0.1f, 5.0f);
    pin->m_scale = safeInitialScale;
    pin->m_zoomCurScale = static_cast<double>(safeInitialScale);
    pin->m_zoomTargetScale = static_cast<double>(safeInitialScale);
    const int initW = (std::max)(1, static_cast<int>(std::lround(static_cast<double>(image.cols) * safeInitialScale)));
    const int initH = (std::max)(1, static_cast<int>(std::lround(static_cast<double>(image.rows) * safeInitialScale)));
    pin->m_sourceImage = image.clone();  // 保存原图，供右键"复制到剪贴板"
    pin->m_usePerPixelAlpha = imageHasRealTransparency(image);
    if (!cleanBaseImage.empty() &&
        cleanBaseImage.cols == image.cols &&
        cleanBaseImage.rows == image.rows) {
        pin->m_cleanBaseImage = cleanBaseImage.clone();
        pin->m_markupElements = std::move(markupElements);
    } else {
        // 写时复制 (COW)：未产生标注/原地滤镜修改前与 m_sourceImage 共享同一 cv::Mat 像素缓冲区，
        // 单张 4K 贴图立省 ~33 MB CPU 内存，任何原地修改前均会分离拷贝。
        pin->m_cleanBaseImage = pin->m_sourceImage;
        pin->m_markupElements.clear();
    }
    pin->m_cardCornerRadius = (std::max)(0.0f, cardCornerRadius);
    pin->m_showShadow = globalShowShadow();
    pin->m_pinnedSourceText = std::move(sourceText);
    pin->m_contentFingerprint = PinPasteCoordinator::computeContentFingerprint(pin->m_sourceImage, pin->m_pinnedSourceText);
    if (s_activeGroupFilter >= PinGroupConstants::kMinGroupId &&
        s_activeGroupFilter <= PinGroupConstants::kMaxGroupId) {
        pin->m_groupId = s_activeGroupFilter;
    }

    if (!pin->initWindow(GetModuleHandleW(nullptr), x, y, initW, initH)) {
        LOG_ERROR("贴图窗口创建失败");
        return nullptr;
    }

    pin->updateWindowCornerRegion();

    if (!pin->createRenderResources(image)) {
        LOG_ERROR("贴图窗口渲染资源创建失败");
        return nullptr;
    }

    if (!pin->m_pinnedSourceText.empty()) {
        // 微晶字签/色卡签直接内嵌零误差原始纯文本块（优先使用 DirectWrite 精确逐行字符盒），免启后台 OCR 线程
        std::lock_guard<std::mutex> lock(pin->m_ocrMutex);
        pin->m_ocrBlocks.clear();
        if (!precomputedTextBlocks.empty()) {
            pin->m_ocrBlocks = std::move(precomputedTextBlocks);
        } else {
            const std::string cardUtf8 = tools3000::core::WinUtils::wstringToUtf8(pin->m_pinnedSourceText);
            // 回退安全内缩：为左侧 6 点抓手与四周留白保留安全区，杜绝吃满整张卡片
            const int insetLeft = (std::min)(24, image.cols / 5);
            const int insetRight = (std::min)(16, image.cols / 6);
            const int insetY = (std::min)(10, image.rows / 5);
            const cv::Rect cardBox(
                insetLeft, insetY,
                (std::max)(1, image.cols - insetLeft - insetRight),
                (std::max)(1, image.rows - insetY * 2));
            pin->m_ocrBlocks.push_back(PinOcrBlock{
                cardUtf8,
                cardBox,
                tools3000::ocr::OcrEngine::buildProportionalCharBoxes(cardUtf8, cardBox)
            });
        }
        pin->m_ocrReady = true;
    }

    ShowWindow(pin->m_hwnd, SW_SHOW);
    s_instances.push_back(pin);
    s_allHidden = false;
    pin->focusWindow();
    pin->render();
    syncPinZOrderPool(pin->m_hwnd);
    refreshGroupBar();
    // 超过 256MB 全局热像素预算时，自动按 LRU 将后台非活跃贴图 CPU 矩阵转入无损压缩槽（保留其屏幕 D2D 纹理零闪烁）
    enforceGlobalPinMemoryBudget(pin.get());

    if (autoStartLiveOcr && pin->m_pinnedSourceText.empty() && pin->isLiveTextEnabled()) {
        wchar_t testEnvBuf[8]{};
        const DWORD envLen = GetEnvironmentVariableW(
            L"TOOLS3000_TEST_MODE", testEnvBuf, static_cast<DWORD>(std::size(testEnvBuf)));
        const bool inTestMode = (envLen > 0 && testEnvBuf[0] == L'1');
        if (!inTestMode) {
            if (shouldDeferPinAutoWarmupOcr(image.cols, image.rows, s_instances.size())) {
                // 4K 巨图 / 长截图 / 多贴图模式：标记为按需悬停触发（鼠标首次移入贴图或点击识别时立即 P0 队首插队）
                pin->m_ocrDeferredUntilHover.store(true, std::memory_order_release);
            } else {
                // 普通尺寸贴图：送入全局单飞调度器平滑静默预热（排队 0 克隆，鼠标移上贴图 0ms 瞬时响应选字）
                pin->ensureOcrExecutedAsync(true);
            }
        }
    }
    LOG_INFO("贴图窗口已创建: {}x{} @ ({},{}), 总数={}", image.cols, image.rows, x, y, s_instances.size());
    tools3000::core::StatsManager::instance().recordFeatureUsage("use_pin");

    return pin;
}

PinWindow::PinWindow() = default;

void PinWindow::releaseGraphicsResources() noexcept {
    releaseZoomStage();
    if (m_zoomTimerPeriod) {
        m_zoomTimerPeriod->release();
    }
    m_bitmapTiles.clear();
    m_bitmap.Reset();
    m_foldPreviewBitmap.Reset();
    m_uploadedBitmapWidth = 0;
    m_uploadedBitmapHeight = 0;
    tools3000::core::gpu::trimD2DRenderTargetResources(m_renderTarget.Get());
    resetRenderTargets();
    m_uiLeadTextFormat.Reset();
    m_uiCenterTextFormat.Reset();
    m_dwriteFactory.Reset();
    m_d2dFactory.Reset();
}

void PinWindow::close() {
    // 保活: 下面的 erase 会丢弃 s_instances 中指向自身的最后一个 shared_ptr，
    // 若不先持有自身引用，this 会在本函数执行途中被析构 (use-after-free)。
    // close() 通常从 pinWndProc (双击/右键) 内被调用，UAF 会偶发崩溃。
    std::shared_ptr<PinWindow> keepAlive;
    try {
        keepAlive = shared_from_this();
    } catch (const std::bad_weak_ptr&) {
        // 理论上不会发生 (实例总由 create() 用 shared_ptr 持有)
    }

    const int closedGroup = m_groupId;
    if (m_pinInstanceId != 0) {
        PinOcrScheduler::instance().cancelPending(m_pinInstanceId);
    }
    stopZoomAnimation(false);
    stopGifAnimTimer();
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdColorToast);
    }
    if (m_cropMode) {
        cancelCropMode();
    }
    if (m_editingTextReplaceIdx >= 0) {
        if (m_hwnd && IsWindow(m_hwnd)) {
            KillTimer(m_hwnd, 3);
        }
        m_editingTextReplaceIdx = -1;
        m_editingTextReplaceBackup.clear();
        m_editingTextReplaceWasNew = false;
        clearTextReplaceToolbarRects();
    }
    pushSnapshotToRecycleBin();
    PinContextMenu::instance().dismiss();
    if (m_hwnd) {
        if (PinNotePopup::instance().isOwnedBy(m_hwnd)) PinNotePopup::instance().close(false);
        PinFloatingBarWindow::instance().hideIfOwnedBy(m_hwnd);
        PinNoteCaptionWindow::instance().hideIfOwnedBy(m_hwnd);
        PinBorderChromeWindow::instance().hideIfOwnedBy(m_hwnd);
    }
    clearTranslationState();
    releaseGraphicsResources();
    HWND hwndToDestroy = std::exchange(m_hwnd, nullptr);
    {
        std::lock_guard<std::mutex> vLock(m_imageVaultMutex);
        m_sourceImage.release();
        m_cleanBaseImage.release();
        m_sourceVault.clear();
        m_cleanBaseVault.clear();
        m_vaultSharesCleanWithSource = false;
    }
    m_gifFrames.clear();
    m_gifFrameDelaysMs.clear();
    m_markupElements.clear();
    if (hwndToDestroy && IsWindow(hwndToDestroy)) {
        DestroyWindow(hwndToDestroy);
    }
    // 从全局列表移除已失效的实例
    s_instances.erase(
        std::remove_if(s_instances.begin(), s_instances.end(),
                       [](const auto& p) { return !p || !p->isAlive(); }),
        s_instances.end()
    );
    if (s_instances.empty()) {
        s_activeGroupFilter = PinGroupConstants::kFilterAllGroups;
        PinBorderChromeWindow::instance().setLowestPinAnchor(nullptr);
        PinGroupBarOverlay::instance().shutdown();
        broadcastGroupStateChanged();
    } else {
        syncPinZOrderPool();
        if (closedGroup >= PinGroupConstants::kMinGroupId &&
            s_activeGroupFilter == closedGroup &&
            countInGroup(closedGroup) == 0) {
            setActiveGroupFilter(PinGroupConstants::kFilterAllGroups);
        } else {
            refreshGroupBar();
        }
    }
    // 单张贴图关闭属于明确冷路径（4K 贴图含 CPU+GPU 可达 60~100 MB），及时归还系统工作集
    tools3000::core::WinUtils::trimWorkingSet();
}

void PinWindow::closeAll() {
    PinContextMenu::instance().dismiss();
    PinNotePopup::instance().close(false);
    PinFloatingBarWindow::instance().hide();
    PinNoteCaptionWindow::instance().hideAll();
    PinBorderChromeWindow::instance().hide();
    std::vector<std::shared_ptr<PinWindow>> targets = std::move(s_instances);
    s_instances.clear();
    const bool shuttingDown = s_ocrShuttingDown.load(std::memory_order_acquire);
    if (shuttingDown) {
        PinRecycleBin::instance().clear();
    }
    for (auto& pin : targets) {
        if (pin) {
            if (pin->m_pinInstanceId != 0) {
                PinOcrScheduler::instance().cancelPending(pin->m_pinInstanceId);
            }
            pin->stopZoomAnimation(false);
            pin->stopGifAnimTimer();
            if (!shuttingDown) {
                pin->pushSnapshotToRecycleBin();
            }
            pin->clearTranslationState();
            {
                std::lock_guard<std::mutex> vLock(pin->m_imageVaultMutex);
                pin->m_sourceImage.release();
                pin->m_cleanBaseImage.release();
                pin->m_sourceVault.clear();
                pin->m_cleanBaseVault.clear();
                pin->m_vaultSharesCleanWithSource = false;
            }
            pin->m_gifFrames.clear();
            pin->m_gifFrameDelaysMs.clear();
            pin->m_markupElements.clear();
            pin->releaseGraphicsResources();
            HWND hwndToDestroy = std::exchange(pin->m_hwnd, nullptr);
            if (hwndToDestroy && IsWindow(hwndToDestroy)) {
                DestroyWindow(hwndToDestroy);
            }
        }
    }
    s_instances.clear();
    s_allHidden = false;
    s_activeGroupFilter = PinGroupConstants::kFilterAllGroups;
    s_createdGroups.fill(false);
    PinGroupBarOverlay::instance().shutdown();
    if (s_ocrShuttingDown.load(std::memory_order_acquire)) {
        PinNotePopup::instance().shutdown();
        PinNoteCaptionWindow::instance().shutdown();
        PinFloatingBarWindow::instance().shutdown();
        PinBorderChromeWindow::instance().shutdown();
        PinZoomStage::unregisterWindowClass();
        UnregisterClassW(PIN_CLASS, GetModuleHandleW(nullptr));
        s_classRegistered = false;
    }
    broadcastGroupStateChanged();
    tools3000::core::WinUtils::trimWorkingSet();
    LOG_INFO("所有贴图窗口已关闭并释放资源");
}

void PinWindow::closeAllExcept(const PinWindow* keepPin) {
    PinContextMenu::instance().dismiss();
    std::vector<std::shared_ptr<PinWindow>> toClose;
    toClose.reserve(s_instances.size());
    for (const auto& pin : s_instances) {
        if (pin && pin.get() != keepPin && pin->isAlive()) {
            toClose.push_back(pin);
        }
    }
    if (toClose.empty()) return;

    for (auto& pin : toClose) {
        if (pin->m_pinInstanceId != 0) {
            PinOcrScheduler::instance().cancelPending(pin->m_pinInstanceId);
        }
        pin->stopZoomAnimation(false);
        pin->stopGifAnimTimer();
        pin->pushSnapshotToRecycleBin();
        pin->clearTranslationState();
        {
            std::lock_guard<std::mutex> vLock(pin->m_imageVaultMutex);
            pin->m_sourceImage.release();
            pin->m_cleanBaseImage.release();
            pin->m_sourceVault.clear();
            pin->m_cleanBaseVault.clear();
            pin->m_vaultSharesCleanWithSource = false;
        }
        pin->m_gifFrames.clear();
        pin->m_gifFrameDelaysMs.clear();
        pin->m_markupElements.clear();
        pin->releaseGraphicsResources();
        HWND hwndToDestroy = std::exchange(pin->m_hwnd, nullptr);
        if (hwndToDestroy && IsWindow(hwndToDestroy)) {
            DestroyWindow(hwndToDestroy);
        }
    }

    s_instances.erase(
        std::remove_if(s_instances.begin(), s_instances.end(),
                       [](const auto& p) { return !p || !p->isAlive(); }),
        s_instances.end());

    if (keepPin && keepPin->m_groupId >= PinGroupConstants::kMinGroupId &&
        s_activeGroupFilter != PinGroupConstants::kFilterAllGroups &&
        s_activeGroupFilter != keepPin->m_groupId) {
        setActiveGroupFilter(PinGroupConstants::kFilterAllGroups);
    } else {
        refreshGroupBar();
    }
    tools3000::core::WinUtils::trimWorkingSet();
}

PinHoverToolbarOptions PinWindow::configuredHoverToolbarOptions() noexcept {
    auto& cfg = tools3000::core::ConfigManager::instance();
    PinHoverToolbarOptions opts{};
    opts.showAnnotate = cfg.get<bool>("/capture/pinToolbarShowAnnotate", true);
    opts.showOcr = cfg.get<bool>("/capture/pinToolbarShowOcr", true);
    opts.showTranslate = cfg.get<bool>("/capture/pinToolbarShowTranslate", true);
    return opts;
}

bool PinWindow::isDragFirstInteractionMode() noexcept {
    const std::string mode = tools3000::core::ConfigManager::instance().get<std::string>(
        "/capture/pinInteractionMode", "text_first");
    return mode == "drag_first";
}

bool PinWindow::isPinBorderEnabled() noexcept {
    return tools3000::core::ConfigManager::instance().get<bool>("/capture/pinShowBorder", true);
}

PinBorderStyle PinWindow::pinBorderStyle() noexcept {
    const std::string raw = tools3000::core::ConfigManager::instance().get<std::string>(
        "/capture/pinBorderStyle", "soft_glow");
    return parsePinBorderStyle(raw);
}

bool PinWindow::globalShowShadow() {
    return tools3000::core::ConfigManager::instance().get<bool>("/capture/pinShowShadow", true);
}

void PinWindow::setGlobalShowShadow(bool show) {
    const bool prevShadow = s_globalShowShadow.load(std::memory_order_acquire);
    const bool anyPinDiffers = std::any_of(s_instances.begin(), s_instances.end(), [show](const auto& pin) {
        return pin && pin->isAlive() && pin->m_showShadow != show;
    });
    if (prevShadow == show && globalShowShadow() == show && !anyPinDiffers) return;
    s_globalShowShadow.store(show, std::memory_order_release);
    tools3000::core::ConfigManager::instance().set<bool>("/capture/pinShowShadow", show);
    for (auto& pin : s_instances) {
        if (!pin || !pin->isAlive()) continue;
        pin->m_showShadow = show;
        if (pin->m_hwnd && IsWindow(pin->m_hwnd) && IsWindowVisible(pin->m_hwnd)) {
            if (pin->m_zoomStageActive && pin->m_zoomStage && pin->m_zoomStage->isActive()) {
                pin->renderCurrentZoomStageFrame();
            } else {
                pin->render();
            }
        }
    }
    syncPinZOrderPool();
    LOG_INFO("PinWindow: global showShadow set to {}", show ? "true" : "false");
}

void PinWindow::setShowShadow(bool show) {
    if (m_showShadow == show) return;
    m_showShadow = show;
    if (m_hwnd && IsWindow(m_hwnd) && IsWindowVisible(m_hwnd)) {
        if (m_zoomStageActive && m_zoomStage && m_zoomStage->isActive()) {
            renderCurrentZoomStageFrame();
        } else {
            render();
        }
        syncPinZOrderPool();
    }
    PinSessionStore::instance().scheduleSave();
}

bool PinWindow::showShadow() const {
    return m_showShadow;
}

void PinWindow::setAlwaysOnTop(bool alwaysOnTop) {
    if (!m_hwnd || !IsWindow(m_hwnd)) {
        m_alwaysOnTop = alwaysOnTop;
        return;
    }
    if (m_alwaysOnTop == alwaysOnTop) {
        return;
    }
    if (m_zoomAnimating || m_zoomStageActive) {
        stopZoomAnimation(true);
    }
    m_alwaysOnTop = alwaysOnTop;
    SetWindowPos(
        m_hwnd,
        alwaysOnTop ? HWND_TOPMOST : HWND_NOTOPMOST,
        0, 0, 0, 0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    if (alwaysOnTop) {
        syncPinZOrderPool(m_hwnd);
    } else {
        // 取消置顶后仍维持当前激活贴图位于普通窗口帯最前，且同步将其光边与悬浮栏降入普通帯
        syncPinZOrderPool(m_hwnd);
    }
    render();
    PinSessionStore::instance().scheduleSave();
    LOG_INFO("PinWindow: alwaysOnTop set to {}", alwaysOnTop ? "true" : "false");
    const bool isZh = tools3000::core::isUiLanguageChinese();
    tools3000::core::EventBus::instance().publish(
        tools3000::core::ShowToastEvent{
            alwaysOnTop
                ? std::wstring(tools3000::core::trWCstrFor(isZh, L"贴图已恢复始终置顶", L"Pin always on top enabled"))
                : std::wstring(tools3000::core::trWCstrFor(isZh, L"贴图已取消置顶（普通窗口层级）", L"Pin always on top disabled (normal window layer)"))});
}

HWND PinWindow::findLowestVisiblePinHwnd() noexcept {
    std::vector<HWND> visiblePins;
    visiblePins.reserve(s_instances.size());
    for (const auto& pin : s_instances) {
        if (!pin || !pin->isAlive() || !pin->m_hwnd || !IsWindow(pin->m_hwnd) || !IsWindowVisible(pin->m_hwnd)) {
            continue;
        }
        if ((GetWindowLongPtrW(pin->m_hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0) {
            visiblePins.push_back(pin->m_hwnd);
        }
    }
    if (visiblePins.empty()) return nullptr;
    if (visiblePins.size() == 1) return visiblePins[0];

    HWND lowest = nullptr;
    int guard = 0;
    for (HWND cur = GetTopWindow(nullptr); cur && guard++ < 512; cur = GetWindow(cur, GW_HWNDNEXT)) {
        if ((GetWindowLongPtrW(cur, GWL_EXSTYLE) & WS_EX_TOPMOST) == 0) break;
        for (HWND pinHwnd : visiblePins) {
            if (cur == pinHwnd) {
                lowest = cur;
                break;
            }
        }
    }
    return lowest ? lowest : visiblePins.front();
}

void PinWindow::syncPinZOrderPool(HWND raisedPinHwnd) noexcept {
    static thread_local bool s_inZOrderSync = false;
    if (s_inZOrderSync) return;
    s_inZOrderSync = true;
    struct SyncGuard {
        bool& flag;
        ~SyncGuard() noexcept { flag = false; }
    } guard{s_inZOrderSync};

    auto isTopmostHwnd = [](HWND h) noexcept -> bool {
        return h && IsWindow(h) && ((GetWindowLongPtrW(h, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0);
    };

    const HWND activeMenuRoot = PinContextMenu::instance().activeRootHwnd();
    const bool menuValid = isTopmostHwnd(activeMenuRoot);

    const auto& floatingBar = PinFloatingBarWindow::instance();
    const HWND barHwnd = floatingBar.isVisible() ? floatingBar.hwnd() : nullptr;
    const HWND barOwner = floatingBar.ownerHwnd();
    const bool barValid = (barHwnd && IsWindow(barHwnd) && IsWindowVisible(barHwnd));

    if (raisedPinHwnd && IsWindow(raisedPinHwnd) && IsWindowVisible(raisedPinHwnd)) {
        const bool raisedTopmost = isTopmostHwnd(raisedPinHwnd);
        const bool barOwnedByRaised = (barValid && barOwner == raisedPinHwnd);
        if (raisedTopmost) {
            // 置顶帯池顶边界：[活动菜单] > [宿主悬浮栏(若归属本贴图)] > [本次置前贴图本体]
            // 关键修复：必须先把归属本贴图的 barHwnd 抬至顶部，绝不能把 raisedPinHwnd 插到还停在下层贴图底下的旧 barHwnd 后面！
            HWND insertAfter = menuValid ? activeMenuRoot : HWND_TOPMOST;
            if (barOwnedByRaised) {
                if (!isTopmostHwnd(barHwnd)) {
                    SetWindowPos(barHwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                SetWindowPos(barHwnd, insertAfter, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                insertAfter = barHwnd;
            }
            SetWindowPos(raisedPinHwnd, insertAfter, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            if (barValid && !barOwnedByRaised && barOwner && IsWindow(barOwner)) {
                const bool otherOwnerTopmost = isTopmostHwnd(barOwner);
                if (isTopmostHwnd(barHwnd) != otherOwnerTopmost) {
                    SetWindowPos(barHwnd, otherOwnerTopmost ? HWND_TOPMOST : HWND_NOTOPMOST,
                                 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                SetWindowPos(barHwnd,
                             PinFloatingBarWindow::resolveInsertAfter(barHwnd, barOwner, activeMenuRoot),
                             0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        } else {
            // 普通帯（#204 取消置顶贴图）：严格留在普通窗口帯顶部，绝不升回 HWND_TOPMOST
            HWND insertAfter = HWND_TOP;
            if (barOwnedByRaised) {
                if (isTopmostHwnd(barHwnd)) {
                    SetWindowPos(barHwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                SetWindowPos(barHwnd, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                insertAfter = barHwnd;
            }
            SetWindowPos(raisedPinHwnd, insertAfter, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    } else if (barValid && barOwner && IsWindow(barOwner)) {
        const bool ownerTopmost = isTopmostHwnd(barOwner);
        if (isTopmostHwnd(barHwnd) != ownerTopmost) {
            SetWindowPos(barHwnd, ownerTopmost ? HWND_TOPMOST : HWND_NOTOPMOST,
                         0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        SetWindowPos(barHwnd,
                     PinFloatingBarWindow::resolveInsertAfter(barHwnd, barOwner, activeMenuRoot),
                     0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }

    // 单图紧锚同步：每张可见贴图的外扩光环/投影严格紧贴其宿主本体正下方且与宿主同帯
    const HWND lowestPin = findLowestVisiblePinHwnd();
    PinBorderChromeWindow::instance().syncAllChromeZOrder(lowestPin);
}

bool PinWindow::isHoverToolbarVisible() const noexcept {
    if (m_hoverAlpha > 0.01f &&
        m_toolbarRect.right > m_toolbarRect.left &&
        m_toolbarRect.bottom > m_toolbarRect.top) {
        return true;
    }
    const auto& bar = PinFloatingBarWindow::instance();
    return m_hwnd && bar.isVisible() && bar.ownerHwnd() == m_hwnd &&
           bar.activeKind() == PinFloatingBarKind::HoverToolbar;
}

void PinWindow::toggleHideAll() {
    const bool zh = tools3000::core::isUiLanguageChinese();
    size_t aliveCount = 0;
    bool anyVisible = false;
    for (auto& pin : s_instances) {
        if (!pin || !pin->isAlive() || !pin->m_hwnd || !IsWindow(pin->m_hwnd)) continue;
        ++aliveCount;
        if (IsWindowVisible(pin->m_hwnd)) {
            anyVisible = true;
        }
    }
    if (aliveCount == 0) {
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(zh, L"当前没有屏幕贴图", L"No desktop pins")});
        return;
    }

    // 智能切换：有任意可见贴图 -> 全部隐藏；全部隐藏 -> 全部恢复显示
    const bool show = !anyVisible;
    if (show && s_activeGroupFilter != PinGroupConstants::kFilterAllGroups) {
        // 智能兜底：恢复显示时若当前分组过滤下命中 0 张贴图但总贴图数 > 0，自动切回全部分组确保必定恢复可见
        size_t matched = 0;
        for (const auto& pin : s_instances) {
            if (pin && pin->isAlive() && pin->m_groupId == s_activeGroupFilter) {
                ++matched;
            }
        }
        if (matched == 0) {
            s_activeGroupFilter = PinGroupConstants::kFilterAllGroups;
        }
    }

    if (!show) {
        PinFloatingBarWindow::instance().hide();
        PinNoteCaptionWindow::instance().hideAll();
        PinBorderChromeWindow::instance().hide();
    }

    size_t affectedCount = 0;
    for (auto& pin : s_instances) {
        if (!pin || !pin->isAlive() || !pin->m_hwnd || !IsWindow(pin->m_hwnd)) continue;
        if (pin->m_zoomAnimating || pin->m_zoomStageActive) {
            pin->stopZoomAnimation(true);
        }
        if (show) {
            const bool matchFilter = (s_activeGroupFilter == PinGroupConstants::kFilterAllGroups) ||
                                     (pin->m_groupId == s_activeGroupFilter);
            ShowWindow(pin->m_hwnd, matchFilter ? SW_SHOWNOACTIVATE : SW_HIDE);
            if (matchFilter) {
                pin->render();
                if (pin->isGifPlaying() && !pin->m_folded) {
                    pin->scheduleNextGifFrameTimer();
                }
                ++affectedCount;
            }
        } else {
            ShowWindow(pin->m_hwnd, SW_HIDE);
            pin->enterHiddenDormantState();
            ++affectedCount;
        }
    }
    s_allHidden = !show;
    if (!show) {
        // 一键隐藏全部贴图属于显式冷退场路径：卸载全部大尺寸 D2D 纹理与无损压缩 CPU 像素后归还系统工作集
        tools3000::core::WinUtils::trimWorkingSet();
    } else {
        syncPinZOrderPool();
        enforceGlobalPinMemoryBudget();
    }
    refreshGroupBar();

    const std::wstring toastMsg = show
        ? (zh ? std::format(L"已显示全部贴图 ({} 张)", affectedCount)
              : std::format(L"Shown all pins ({})", affectedCount))
        : (zh ? std::format(L"已隐藏全部贴图 ({} 张)", affectedCount)
              : std::format(L"Hid all pins ({})", affectedCount));
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{toastMsg});
    LOG_INFO("所有贴图已{}", show ? "显示" : "隐藏");
}

std::vector<cv::Mat> PinWindow::collectVisiblePinImages() {
    std::vector<cv::Mat> result;
    result.reserve((std::min)(s_instances.size(), static_cast<size_t>(24)));
    for (const auto& pin : s_instances) {
        if (result.size() >= 24) break;
        if (!pin || !pin->isAlive() || !pin->m_hwnd || !IsWindow(pin->m_hwnd)) continue;
        if (s_activeGroupFilter != PinGroupConstants::kFilterAllGroups &&
            pin->m_groupId != s_activeGroupFilter) {
            continue;
        }
        const cv::Mat& img = pin->sourceImage();
        if (!img.empty() && img.cols >= 2 && img.rows >= 2) {
            result.push_back(img.clone());
        }
    }
    return result;
}

void PinWindow::openCollageFromVisiblePins() {
    auto imgs = collectVisiblePinImages();
    if (imgs.size() >= 2) {
        const auto initMode = (imgs.size() >= 4) ? CollageLayoutMode::Grid2 : CollageLayoutMode::Vertical;
        CollageEditorWindow::instance().openWithImages(std::move(imgs), initMode);
    } else {
        const bool isZh = tools3000::core::isUiLanguageChinese();
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"至少需要 2 张贴图才能合并拼图", L"At least 2 pins are required for collage")});
    }
}

bool PinWindow::matchesUndoCloseHotkey(WPARAM vk, bool ctrl, bool alt, bool shift) {
    const auto hk = tools3000::core::HotkeyManager::instance().getHotkeyDef("Pin Undo Close");
    if (!hk.has_value() || hk->isEmpty() || hk->isDoubleTap() || hk->virtualKey != static_cast<UINT>(vk)) {
        return false;
    }
    const auto curMods = static_cast<tools3000::core::ModKey>(
        (ctrl ? MOD_CONTROL : 0) | (alt ? MOD_ALT : 0) | (shift ? MOD_SHIFT : 0));
    return hk->modifiers == curMods;
}

void PinWindow::arrangeAll(int groupFilter) {
    if (s_instances.empty()) return;
    s_allHidden = false;

    const int effectiveFilter = (groupFilter == kArrangeUseActiveFilter)
        ? s_activeGroupFilter
        : ((groupFilter == PinGroupConstants::kFilterAllGroups)
               ? PinGroupConstants::kFilterAllGroups
               : PinGroupPalette::normalizeGroupId(groupFilter));
    s_activeGroupFilter = effectiveFilter;

    std::vector<std::shared_ptr<PinWindow>> targets;
    targets.reserve(s_instances.size());
    bool hasGroupedPins = false;
    for (auto& pin : s_instances) {
        if (!pin || !pin->isAlive() || !pin->m_hwnd || !IsWindow(pin->m_hwnd)) continue;
        if (pin->m_groupId >= PinGroupConstants::kMinGroupId) {
            hasGroupedPins = true;
        }
        const bool matchFilter = (effectiveFilter == PinGroupConstants::kFilterAllGroups) ||
                                 (pin->m_groupId == effectiveFilter);
        if (matchFilter) {
            targets.push_back(pin);
        } else {
            ShowWindow(pin->m_hwnd, SW_HIDE);
        }
    }
    if (targets.empty()) {
        refreshGroupBar();
        return;
    }

    const HWND anchorHwnd = targets.back()->m_hwnd;
    const HMONITOR mon = anchorHwnd
        ? MonitorFromWindow(anchorHwnd, MONITOR_DEFAULTTOPRIMARY)
        : MonitorFromPoint(POINT{0, 0}, MONITOR_DEFAULTTOPRIMARY);
    const RECT wa = tools3000::core::dpi::workArea(mon);
    const float monScale = std::clamp(tools3000::core::WinUtils::getUiScaleForMonitor(mon), 1.0f, 4.0f);

    std::vector<PinGridItemInput> layoutInputs;
    layoutInputs.reserve(targets.size());
    for (const auto& pin : targets) {
        if (pin->m_zoomAnimating || pin->m_zoomStageActive) {
            pin->stopZoomAnimation(true);
        }
        RECT rc{};
        GetWindowRect(pin->m_hwnd, &rc);
        const int curW = (std::max)(1, static_cast<int>(rc.right - rc.left));
        const int curH = (std::max)(1, static_cast<int>(rc.bottom - rc.top));
        if (pin->m_folded) {
            layoutInputs.push_back(PinGridItemInput{curW, curH, /*preserveSize=*/true});
        } else {
            const int baseW = pin->m_origWidth > 0 ? pin->m_origWidth : curW;
            const int baseH = pin->m_origHeight > 0 ? pin->m_origHeight : curH;
            layoutInputs.push_back(PinGridItemInput{baseW, baseH, /*preserveSize=*/false});
        }
    }

    const auto cells = computeAdaptiveGridTileLayout(wa, layoutInputs, monScale, hasGroupedPins);
    for (size_t idx = 0; idx < targets.size() && idx < cells.size(); ++idx) {
        auto& pin = targets[idx];
        const auto& cell = cells[idx];
        ShowWindow(pin->m_hwnd, SW_SHOWNOACTIVATE);
        if (pin->m_folded) {
            SetWindowPos(pin->m_hwnd, pin->m_alwaysOnTop ? HWND_TOPMOST : HWND_NOTOPMOST,
                         cell.x, cell.y, cell.width, cell.height, SWP_NOACTIVATE);
            pin->updateWindowCornerRegion();
            pin->resizeRenderTarget(static_cast<UINT>(cell.width), static_cast<UINT>(cell.height));
            pin->render();
        } else {
            const float newScale = (pin->m_origWidth > 0 && pin->m_origHeight > 0)
                ? std::clamp(
                      (std::min)(static_cast<float>(cell.width) / static_cast<float>(pin->m_origWidth),
                                 static_cast<float>(cell.height) / static_cast<float>(pin->m_origHeight)),
                      0.1f, 5.0f)
                : pin->m_scale;
            pin->m_scale = newScale;
            pin->m_zoomCurScale = static_cast<double>(newScale);
            pin->m_zoomTargetScale = static_cast<double>(newScale);
            SetWindowPos(pin->m_hwnd, pin->m_alwaysOnTop ? HWND_TOPMOST : HWND_NOTOPMOST,
                         cell.x, cell.y, cell.width, cell.height, SWP_NOACTIVATE);
            pin->updateWindowCornerRegion();
            pin->resizeRenderTarget(static_cast<UINT>(cell.width), static_cast<UINT>(cell.height));
            pin->syncUploadedTextureResolutionIfNeeded(cell.width, cell.height);
            pin->render();
        }
    }

    syncPinZOrderPool();
    refreshGroupBar();
    LOG_INFO("已整理 {} 张贴图", targets.size());
}

size_t PinWindow::countInGroup(int groupId) noexcept {
    const int norm = PinGroupPalette::normalizeGroupId(groupId);
    size_t cnt = 0;
    for (const auto& pin : s_instances) {
        if (pin && pin->isAlive() && pin->m_groupId == norm) {
            ++cnt;
        }
    }
    return cnt;
}

void PinWindow::ensureExplicitGroupCreated(int groupId) noexcept {
    const int norm = PinGroupPalette::normalizeGroupId(groupId);
    if (norm != PinGroupConstants::kUngroupedId) {
        s_createdGroups[static_cast<size_t>(norm)] = true;
    }
}

void PinWindow::refreshAllVisualsAndGroupBar() {
    PinGroupPalette::ensureLoadedFromConfig();
    for (auto& pin : s_instances) {
        if (!pin || !pin->isAlive() || !pin->m_hwnd) continue;
        if (pin->m_folded) {
            RECT curRc{};
            GetWindowRect(pin->m_hwnd, &curRc);
            const float dpiScale = tools3000::core::WinUtils::getUiScale(pin->m_hwnd);
            pin->m_dpiScale = dpiScale;
            const SIZE foldSz = pin->computeFoldCapsuleSize(dpiScale);
            SetWindowPos(pin->m_hwnd, nullptr, curRc.left, curRc.top, foldSz.cx, foldSz.cy,
                         SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            pin->resizeRenderTarget(static_cast<UINT>(foldSz.cx), static_cast<UINT>(foldSz.cy));
            if (!pin->m_usePerPixelAlpha) {
                tools3000::core::WinUtils::applyUniversalRoundedCorners(
                    pin->m_hwnd, foldSz.cx, foldSz.cy,
                    PinFoldThumbnailPolicy::computeThumbCornerRadiusPx(dpiScale));
            }
        }
        if (IsWindowVisible(pin->m_hwnd)) {
            pin->render();
        }
    }
    refreshGroupBar();
}

bool PinWindow::isExplicitGroupCreated(int groupId) noexcept {
    const int norm = PinGroupPalette::normalizeGroupId(groupId);
    if (norm == PinGroupConstants::kUngroupedId) return false;
    return s_createdGroups[static_cast<size_t>(norm)];
}

int PinWindow::nextAvailableGroupId() noexcept {
    for (int g = PinGroupConstants::kMinGroupId; g <= PinGroupConstants::kMaxGroupId; ++g) {
        if (countInGroup(g) == 0 && !s_createdGroups[static_cast<size_t>(g)]) {
            return g;
        }
    }
    return PinGroupConstants::kUngroupedId;
}

int PinWindow::createAndActivateNewGroup(PinWindow* assignPin) {
    const int chosen = nextAvailableGroupId();
    const bool zh = tools3000::core::isUiLanguageChinese();
    if (chosen == PinGroupConstants::kUngroupedId) {
        const std::wstring fullMsg = zh
            ? std::format(L"贴图分组已达上限 ({} 组)", PinGroupConstants::kMaxGroupId)
            : std::format(L"Maximum pin groups reached ({})", PinGroupConstants::kMaxGroupId);
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{fullMsg});
        return PinGroupConstants::kUngroupedId;
    }

    s_createdGroups[static_cast<size_t>(chosen)] = true;
    if (assignPin != nullptr) {
        assignPin->setGroupId(chosen);
        return chosen;
    }

    if (s_instances.empty()) {
        s_activeGroupFilter = chosen;
    }
    PinGroupBarOverlay::instance().triggerTransientPeek();
    refreshGroupBar();

    const std::wstring msg = zh
        ? std::format(L"已新建{}", PinGroupPalette::fullLabel(chosen, true))
        : std::format(L"Created {}", PinGroupPalette::fullLabel(chosen, false));
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
    return chosen;
}

void PinWindow::broadcastGroupStateChanged() {
    std::array<size_t, PinGroupConstants::kMaxGroupId + 1> groupCounts{};
    size_t totalAlive = 0;
    for (const auto& pin : s_instances) {
        if (!pin || !pin->isAlive()) continue;
        ++totalAlive;
        const int g = PinGroupPalette::normalizeGroupId(pin->m_groupId);
        ++groupCounts[static_cast<size_t>(g)];
    }

    const bool zh = tools3000::core::isUiLanguageChinese();
    nlohmann::json groupsJson = nlohmann::json::array();
    for (int g = PinGroupConstants::kMinGroupId; g <= PinGroupConstants::kMaxGroupId; ++g) {
        const size_t cnt = groupCounts[static_cast<size_t>(g)];
        const bool isCreated = s_createdGroups[static_cast<size_t>(g)];
        const bool hasCustom = PinGroupPalette::hasCustomization(g);
        if (cnt == 0 && !isCreated && s_activeGroupFilter != g && !hasCustom) continue;
        groupsJson.push_back({
            {"id", g},
            {"count", static_cast<int>(cnt)},
            {"explicitCreated", isCreated},
            {"shortLabel", tools3000::core::WinUtils::wstringToUtf8(PinGroupPalette::shortLabel(g, zh))},
            {"fullLabel", tools3000::core::WinUtils::wstringToUtf8(PinGroupPalette::fullLabel(g, zh))},
            {"hasCustomization", hasCustom},
            {"customName", tools3000::core::WinUtils::wstringToUtf8(PinGroupPalette::customName(g))},
            {"customColorHex", PinGroupPalette::customColorHex(g)},
            {"defaultColorHex", PinGroupPalette::defaultHex(g)},
            {"colorHex", PinGroupPalette::accentHex(g)}
        });
    }

    nlohmann::json catalogJson = nlohmann::json::array();
    for (int g = PinGroupConstants::kMinGroupId; g <= PinGroupConstants::kMaxGroupId; ++g) {
        const size_t cnt = groupCounts[static_cast<size_t>(g)];
        const bool isCreated = s_createdGroups[static_cast<size_t>(g)];
        const bool hasCustom = PinGroupPalette::hasCustomization(g);
        if (g <= PinGroupConstants::kDefaultQuickGroupCount || cnt > 0 || isCreated || s_activeGroupFilter == g || hasCustom) {
            catalogJson.push_back({
                {"id", g},
                {"count", static_cast<int>(cnt)},
                {"explicitCreated", isCreated},
                {"hasCustomization", hasCustom},
                {"shortLabel", tools3000::core::WinUtils::wstringToUtf8(PinGroupPalette::shortLabel(g, zh))},
                {"fullLabel", tools3000::core::WinUtils::wstringToUtf8(PinGroupPalette::fullLabel(g, zh))},
                {"customName", tools3000::core::WinUtils::wstringToUtf8(PinGroupPalette::customName(g))},
                {"customColorHex", PinGroupPalette::customColorHex(g)},
                {"defaultColorHex", PinGroupPalette::defaultHex(g)},
                {"colorHex", PinGroupPalette::accentHex(g)}
            });
        }
    }
    nlohmann::json palettePresetsJson = nlohmann::json::array();
    const auto& presets = PinGroupPalette::presetPaletteHexes();
    for (int idx = 0; idx < static_cast<int>(presets.size()); ++idx) {
        palettePresetsJson.push_back({
            {"slot", idx + 1},
            {"hex", std::string(presets[static_cast<size_t>(idx)])},
            {"name", tools3000::core::WinUtils::wstringToUtf8(std::wstring(PinGroupPalette::presetColorName(idx + 1, zh)))}
        });
    }

    tools3000::core::MessageBridge::instance().pushEvent("pin:groupsChanged", {
        {"totalCount", static_cast<int>(totalAlive)},
        {"ungroupedCount", static_cast<int>(groupCounts[0])},
        {"activeFilter", s_activeGroupFilter},
        {"allHidden", s_allHidden},
        {"groupBarVisible", PinGroupBarOverlay::instance().isVisible()},
        {"groupBarMode", PinGroupBarOverlay::displayModeToString(
            PinGroupBarOverlay::loadConfiguredDisplayMode())},
        {"maxGroupId", PinGroupConstants::kMaxGroupId},
        {"nextAvailableGroupId", nextAvailableGroupId()},
        {"palettePresets", std::move(palettePresetsJson)},
        {"catalog", std::move(catalogJson)},
        {"groups", std::move(groupsJson)}
    });
    PinSessionStore::instance().scheduleSave();
}

void PinWindow::refreshGroupBar() {
    std::array<size_t, PinGroupConstants::kMaxGroupId + 1> groupCounts{};
    size_t totalAlive = 0;
    for (const auto& pin : s_instances) {
        if (!pin || !pin->isAlive()) continue;
        ++totalAlive;
        const int g = PinGroupPalette::normalizeGroupId(pin->m_groupId);
        ++groupCounts[static_cast<size_t>(g)];
    }
    PinGroupBarOverlay::instance().refresh(
        totalAlive,
        groupCounts[0],
        groupCounts,
        s_createdGroups,
        s_activeGroupFilter,
        s_allHidden);
    broadcastGroupStateChanged();
}

void PinWindow::setGroupId(int groupId) {
    const int target = PinGroupPalette::normalizeGroupId(groupId);
    if (m_groupId == target) return;
    const int prevGroup = m_groupId;
    m_groupId = target;

    if (m_hwnd && IsWindow(m_hwnd) && !s_allHidden) {
        if (m_zoomAnimating || m_zoomStageActive) {
            stopZoomAnimation(true);
        }
        const bool shouldShow = (s_activeGroupFilter == PinGroupConstants::kFilterAllGroups) ||
                                (m_groupId == s_activeGroupFilter);
        ShowWindow(m_hwnd, shouldShow ? SW_SHOWNOACTIVATE : SW_HIDE);
        if (shouldShow) {
            render();
        }
    }

    if (prevGroup >= PinGroupConstants::kMinGroupId &&
        s_activeGroupFilter == prevGroup &&
        countInGroup(prevGroup) == 0) {
        setActiveGroupFilter(PinGroupConstants::kFilterAllGroups);
    } else {
        PinGroupBarOverlay::instance().triggerTransientPeek();
        refreshGroupBar();
    }

    const bool zh = tools3000::core::isUiLanguageChinese();
    std::wstring msg;
    if (m_groupId == PinGroupConstants::kUngroupedId) {
        msg = tools3000::core::trWCstrFor(zh, L"已移出分组", L"Removed from group");
    } else {
        msg = zh
            ? std::format(L"已归入{}", PinGroupPalette::fullLabel(m_groupId, true))
            : std::format(L"Assigned to {}", PinGroupPalette::fullLabel(m_groupId, false));
    }
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
}

void PinWindow::toggleAssignGroup(int groupId) {
    const int target = PinGroupPalette::normalizeGroupId(groupId);
    if (target == PinGroupConstants::kUngroupedId || m_groupId == target) {
        setGroupId(PinGroupConstants::kUngroupedId);
    } else {
        setGroupId(target);
    }
}

void PinWindow::setActiveGroupFilter(int groupFilter) {
    const int norm = PinGroupPalette::normalizeFilter(groupFilter);
    s_activeGroupFilter = norm;
    s_allHidden = false;

    std::shared_ptr<PinWindow> firstVisible;
    for (auto& pin : s_instances) {
        if (!pin || !pin->isAlive() || !pin->m_hwnd) continue;
        if (pin->m_zoomAnimating || pin->m_zoomStageActive) {
            pin->stopZoomAnimation(true);
        }
        const bool visible = (norm == PinGroupConstants::kFilterAllGroups) || (pin->m_groupId == norm);
        ShowWindow(pin->m_hwnd, visible ? SW_SHOWNOACTIVATE : SW_HIDE);
        if (visible) {
            pin->render();
            if (pin->isGifPlaying() && !pin->m_folded) {
                pin->scheduleNextGifFrameTimer();
            }
            if (!firstVisible) {
                firstVisible = pin;
            }
        } else {
            pin->enterHiddenDormantState();
        }
    }
    enforceGlobalPinMemoryBudget(firstVisible.get());
    if (firstVisible && !firstVisible->m_clickThrough) {
        firstVisible->focusWindow();
    } else {
        syncPinZOrderPool();
    }
    PinGroupBarOverlay::instance().triggerTransientPeek();
    refreshGroupBar();
}

int PinWindow::groupAllUngrouped() {
    std::vector<std::shared_ptr<PinWindow>> ungrouped;
    std::array<size_t, PinGroupConstants::kMaxGroupId + 1> counts{};
    for (auto& pin : s_instances) {
        if (!pin || !pin->isAlive()) continue;
        const int g = PinGroupPalette::normalizeGroupId(pin->m_groupId);
        ++counts[static_cast<size_t>(g)];
        if (g == PinGroupConstants::kUngroupedId) {
            ungrouped.push_back(pin);
        }
    }
    if (ungrouped.empty()) {
        return PinGroupConstants::kUngroupedId;
    }

    int chosenGroup = 1;
    bool foundEmpty = false;
    for (int g = PinGroupConstants::kMinGroupId; g <= PinGroupConstants::kMaxGroupId; ++g) {
        if (counts[static_cast<size_t>(g)] == 0 && !s_createdGroups[static_cast<size_t>(g)]) {
            chosenGroup = g;
            foundEmpty = true;
            break;
        }
    }
    if (!foundEmpty) {
        for (int g = PinGroupConstants::kMinGroupId; g <= PinGroupConstants::kMaxGroupId; ++g) {
            if (counts[static_cast<size_t>(g)] == 0) {
                chosenGroup = g;
                foundEmpty = true;
                break;
            }
        }
    }
    if (!foundEmpty) {
        size_t minCnt = counts[1];
        for (int g = 2; g <= PinGroupConstants::kMaxGroupId; ++g) {
            if (counts[static_cast<size_t>(g)] < minCnt) {
                minCnt = counts[static_cast<size_t>(g)];
                chosenGroup = g;
            }
        }
    }

    for (auto& pin : ungrouped) {
        pin->m_groupId = chosenGroup;
        if (pin->m_hwnd && IsWindow(pin->m_hwnd)) {
            const bool show = (s_activeGroupFilter == PinGroupConstants::kFilterAllGroups) ||
                              (s_activeGroupFilter == chosenGroup);
            ShowWindow(pin->m_hwnd, show ? SW_SHOWNOACTIVATE : SW_HIDE);
            if (show) pin->render();
        }
    }
    if (s_activeGroupFilter == PinGroupConstants::kUngroupedId) {
        s_activeGroupFilter = chosenGroup;
    }
    PinGroupBarOverlay::instance().triggerTransientPeek();
    refreshGroupBar();

    const bool zh = tools3000::core::isUiLanguageChinese();
    const std::wstring msg = zh
        ? std::format(L"已将 {} 张贴图编入{}", ungrouped.size(), PinGroupPalette::shortLabel(chosenGroup, true))
        : std::format(L"Grouped {} pins into {}", ungrouped.size(), PinGroupPalette::shortLabel(chosenGroup, false));
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
    return chosenGroup;
}

void PinWindow::arrangeGroup(int groupId) {
    const int norm = PinGroupPalette::normalizeGroupId(groupId);
    if (norm == PinGroupConstants::kUngroupedId) {
        arrangeAll(PinGroupConstants::kFilterAllGroups);
        return;
    }
    arrangeAll(norm);
}

size_t PinWindow::dissolveGroup(int groupId) {
    const int norm = PinGroupPalette::normalizeGroupId(groupId);
    if (norm == PinGroupConstants::kUngroupedId) return 0;

    const bool wasExplicit = s_createdGroups[static_cast<size_t>(norm)];
    s_createdGroups[static_cast<size_t>(norm)] = false;

    size_t countRemoved = 0;
    for (auto& pin : s_instances) {
        if (pin && pin->isAlive() && pin->m_groupId == norm) {
            pin->m_groupId = PinGroupConstants::kUngroupedId;
            ++countRemoved;
        }
    }
    if (countRemoved == 0) {
        if (wasExplicit || s_activeGroupFilter == norm) {
            if (s_activeGroupFilter == norm) {
                s_activeGroupFilter = PinGroupConstants::kFilterAllGroups;
            }
            for (auto& pin : s_instances) {
                if (!pin || !pin->isAlive() || !pin->m_hwnd) continue;
                if (!s_allHidden) {
                    const bool visible = (s_activeGroupFilter == PinGroupConstants::kFilterAllGroups) ||
                                         (pin->m_groupId == s_activeGroupFilter);
                    ShowWindow(pin->m_hwnd, visible ? SW_SHOWNOACTIVATE : SW_HIDE);
                    if (visible) pin->render();
                }
            }
            refreshGroupBar();
        }
        return 0;
    }

    if (s_activeGroupFilter == norm) {
        s_activeGroupFilter = PinGroupConstants::kFilterAllGroups;
    }

    for (auto& pin : s_instances) {
        if (!pin || !pin->isAlive() || !pin->m_hwnd) continue;
        if (!s_allHidden) {
            const bool visible = (s_activeGroupFilter == PinGroupConstants::kFilterAllGroups) ||
                                 (pin->m_groupId == s_activeGroupFilter);
            ShowWindow(pin->m_hwnd, visible ? SW_SHOWNOACTIVATE : SW_HIDE);
            if (visible) pin->render();
        }
    }
    refreshGroupBar();

    const bool zh = tools3000::core::isUiLanguageChinese();
    const std::wstring msg = zh
        ? std::format(L"已移除{}（共 {} 张贴图保留）", PinGroupPalette::shortLabel(norm, true), countRemoved)
        : std::format(L"Ungrouped {} ({} pins kept)", PinGroupPalette::shortLabel(norm, false), countRemoved);
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msg});
    return countRemoved;
}

size_t PinWindow::closeGroup(int groupId) {
    const int norm = PinGroupPalette::normalizeGroupId(groupId);
    if (norm == PinGroupConstants::kUngroupedId) return 0;
    s_createdGroups[static_cast<size_t>(norm)] = false;

    // 先拷贝匹配目标分组的窗口局部快照，再逐个销毁窗口，
    // 防止 DestroyWindow 同步触发 WM_NCDESTROY 修改 s_instances 引发迭代器失效与 UAF
    std::vector<std::shared_ptr<PinWindow>> targets;
    targets.reserve(s_instances.size());
    for (const auto& pin : s_instances) {
        if (pin && pin->isAlive() && pin->m_groupId == norm) {
            targets.push_back(pin);
        }
    }

    size_t closedCount = 0;
    for (auto& pin : targets) {
        if (!pin) continue;
        pin->stopZoomAnimation(false);
        pin->stopGifAnimTimer();
        pin->pushSnapshotToRecycleBin();
        pin->clearTranslationState();
        pin->m_sourceImage.release();
        pin->m_cleanBaseImage.release();
        pin->m_gifFrames.clear();
        pin->m_gifFrameDelaysMs.clear();
        pin->m_markupElements.clear();
        pin->releaseGraphicsResources();
        HWND hwndToDestroy = std::exchange(pin->m_hwnd, nullptr);
        if (hwndToDestroy && IsWindow(hwndToDestroy)) {
            DestroyWindow(hwndToDestroy);
        }
        ++closedCount;
    }

    s_instances.erase(
        std::remove_if(s_instances.begin(), s_instances.end(),
                       [](const auto& p) { return !p || !p->isAlive(); }),
        s_instances.end());

    if (s_instances.empty()) {
        s_activeGroupFilter = PinGroupConstants::kFilterAllGroups;
        PinGroupBarOverlay::instance().shutdown();
        broadcastGroupStateChanged();
        tools3000::core::WinUtils::trimWorkingSet();
    } else if (s_activeGroupFilter == norm) {
        setActiveGroupFilter(PinGroupConstants::kFilterAllGroups);
    } else {
        refreshGroupBar();
    }
    return closedCount;
}

PinWindow::~PinWindow() {
    stopZoomAnimation(false);
    stopGifAnimTimer();
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdColorToast);
    }
    releaseGraphicsResources();
    m_zoomTimerPeriod.reset();
    HWND hwndToDestroy = std::exchange(m_hwnd, nullptr);
    if (hwndToDestroy && IsWindow(hwndToDestroy)) {
        DestroyWindow(hwndToDestroy);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 属性
// ─────────────────────────────────────────────────────────────────────────────

void PinWindow::focusWindow() {
    focusWindowInternal(/*raiseZOrder=*/true);
}

void PinWindow::focusWindowPreserveZOrder() {
    if (PinNotePopup::instance().isOpen()) return;
    focusWindowInternal(/*raiseZOrder=*/false);
}

void PinWindow::focusWindowInternal(bool raiseZOrder) {
    if (!m_hwnd || !IsWindow(m_hwnd) || m_clickThrough) return;

    auto isAliveVisiblePinInSameBand = [selfTopmost = m_alwaysOnTop](HWND candidate) noexcept -> bool {
        if (!candidate || !IsWindow(candidate) || !IsWindowVisible(candidate)) return false;
        const bool candTopmost = (GetWindowLongPtrW(candidate, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0;
        if (candTopmost != selfTopmost) return false;
        for (const auto& pin : s_instances) {
            if (pin && pin->isAlive() && pin->m_hwnd == candidate) {
                return true;
            }
        }
        return false;
    };

    HWND prevAbovePin = nullptr;
    if (!raiseZOrder) {
        int guard = 0;
        for (HWND cur = GetWindow(m_hwnd, GW_HWNDPREV); cur && guard++ < 256; cur = GetWindow(cur, GW_HWNDPREV)) {
            if (isAliveVisiblePinInSameBand(cur)) {
                prevAbovePin = cur;
                break;
            }
        }
    }

    struct SuppressZGuard {
        bool& flag;
        bool prev;
        SuppressZGuard(bool& f, bool enable) noexcept : flag(f), prev(f) {
            if (enable) flag = true;
        }
        ~SuppressZGuard() noexcept { flag = prev; }
    } suppressGuard(m_suppressZOrderRaise, !raiseZOrder);

    HWND fg = GetForegroundWindow();
    if (fg != m_hwnd) {
        const DWORD fgTid = fg ? GetWindowThreadProcessId(fg, nullptr) : 0;
        const DWORD selfTid = GetCurrentThreadId();
        if (raiseZOrder) {
            bool attached = false;
            if (fgTid != 0 && fgTid != selfTid) {
                attached = AttachThreadInput(fgTid, selfTid, TRUE) != FALSE;
            }
            SetForegroundWindow(m_hwnd);
            BringWindowToTop(m_hwnd);
            if (attached) {
                AttachThreadInput(fgTid, selfTid, FALSE);
            }
        } else if (fgTid != selfTid) {
            // 跨进程获焦以承接悬停快捷键：严禁 BringWindowToTop，且借 WM_WINDOWPOSCHANGING 注入 SWP_NOZORDER 守住原层级
            bool attached = false;
            if (fgTid != 0) {
                attached = AttachThreadInput(fgTid, selfTid, TRUE) != FALSE;
            }
            SetForegroundWindow(m_hwnd);
            if (attached) {
                AttachThreadInput(fgTid, selfTid, FALSE);
            }
        }
    } else if (raiseZOrder) {
        // 关键修复：此前悬停保序 (focusWindowPreserveZOrder) 已将 fg 切为 m_hwnd 时，
        // 左键点击/开始拖动仍必须真正抬升至同帯最顶层，杜绝“拖动先截贴图反而从后截贴图底下钻过去”！
        BringWindowToTop(m_hwnd);
    }
    SetActiveWindow(m_hwnd);
    SetFocus(m_hwnd);
    if (!m_focused) {
        m_focused = true;
        InvalidateRect(m_hwnd, nullptr, FALSE);
    }

    if (raiseZOrder) {
        syncPinZOrderPool(m_hwnd);
    } else if (prevAbovePin && IsWindow(prevAbovePin)) {
        // 双保险校验：若系统内核仍试图在跨进程激活时提前当前窗，立即无激活归位至 prevAbovePin 紧下方
        bool movedAbove = false;
        int guard = 0;
        for (HWND cur = GetWindow(m_hwnd, GW_HWNDNEXT); cur && guard++ < 256; cur = GetWindow(cur, GW_HWNDNEXT)) {
            if (cur == prevAbovePin) {
                movedAbove = true;
                break;
            }
        }
        if (movedAbove) {
            m_suppressZOrderRaise = false;
            SetWindowPos(m_hwnd, prevAbovePin, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            syncPinZOrderPool();
        }
    }
}

void PinWindow::applySharpWindowCorners() {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    SetWindowRgn(m_hwnd, nullptr, TRUE);
    // DWMWA_NCRENDERING_POLICY = 2: 透明 Per-Pixel Alpha 贴图禁用系统矩形 DWM 阴影 (1)，不透明贴图启用 (2)
    constexpr DWORD kDwmNcRenderingPolicy = 2;
    const DWORD ncrp = m_usePerPixelAlpha ? 1u : 2u;
    DwmSetWindowAttribute(m_hwnd, kDwmNcRenderingPolicy, &ncrp, sizeof(ncrp));
    // DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_DONOTROUND = 1
    constexpr DWORD kDwmWindowCornerPreference = 33;
    const DWORD pref = 1;
    DwmSetWindowAttribute(m_hwnd, kDwmWindowCornerPreference, &pref, sizeof(pref));
}

void PinWindow::updateWindowCornerRegion() {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    if (m_usePerPixelAlpha) {
        SetWindowRgn(m_hwnd, nullptr, TRUE);
        return;
    }
    RECT rc{};
    GetClientRect(m_hwnd, &rc);
    const int curW = (std::max)(1, static_cast<int>(rc.right - rc.left));
    const int curH = (std::max)(1, static_cast<int>(rc.bottom - rc.top));

    if (m_folded) {
        const float dpiScale = tools3000::core::WinUtils::getUiScale(m_hwnd);
        tools3000::core::WinUtils::applyUniversalRoundedCorners(
            m_hwnd, curW, curH, PinFoldThumbnailPolicy::computeThumbCornerRadiusPx(dpiScale));
        return;
    }

    if (m_cardCornerRadius > 0.5f) {
        BOOL dwmEnabled = FALSE;
        const bool compositionEnabled =
            SUCCEEDED(DwmIsCompositionEnabled(&dwmEnabled)) && (dwmEnabled != FALSE);
        // Windows 11 原生 DWM 硬件圆角 (DWMWCP_ROUND = 8 DIP) 自动附带大半径立体悬浮投影，
        // 彻底取代旧式 2px 硬边灰影与锯齿 RGN，让白底文本卡片一眼呈现悬空漂浮质感；
        // 非 Win11 或缩小至 0.72x 以下时平滑回退至自适应 CreateRoundRectRgn 兜底。
        if (tools3000::core::WinUtils::isWindows11OrNewer() && compositionEnabled && m_scale >= 0.72f) {
            constexpr DWORD kDwmWindowCornerPreference = 33;
            const DWORD roundPref = 2; // DWMWCP_ROUND
            if (SUCCEEDED(DwmSetWindowAttribute(
                    m_hwnd, kDwmWindowCornerPreference, &roundPref, sizeof(roundPref)))) {
                SetWindowRgn(m_hwnd, nullptr, TRUE);
                return;
            }
        }
        const int scaledR = std::clamp(
            static_cast<int>(std::lround(m_cardCornerRadius * m_scale)),
            3, (std::max)(3, (std::min)(curW, curH) / 2));
        constexpr DWORD kDwmWindowCornerPreference = 33;
        const DWORD pref = 1; // DWMWCP_DONOTROUND
        DwmSetWindowAttribute(m_hwnd, kDwmWindowCornerPreference, &pref, sizeof(pref));
        HRGN hRgn = CreateRoundRectRgn(0, 0, curW + 1, curH + 1, scaledR * 2, scaledR * 2);
        if (hRgn) {
            if (!SetWindowRgn(m_hwnd, hRgn, TRUE)) {
                DeleteObject(hRgn);
            }
        }
        return;
    }

    applySharpWindowCorners();
}

void PinWindow::showTransientHudBadge(std::wstring text, uint32_t durationMs, bool triggerInvalidate) {
    m_hudBadgeText = std::move(text);
    m_hudBadgeUntilTick = GetTickCount64() + static_cast<uint64_t>((std::max)(100u, durationMs));
    if (m_hwnd && IsWindow(m_hwnd)) {
        SetTimer(m_hwnd, 2, (std::max)(100u, durationMs) + 25u, nullptr);
        if (triggerInvalidate) {
            InvalidateRect(m_hwnd, nullptr, FALSE);
        }
    }
}

std::wstring PinWindow::activeHudBadgeText() const {
    if (m_hudBadgeText.empty() || GetTickCount64() >= m_hudBadgeUntilTick) {
        return {};
    }
    return m_hudBadgeText;
}

void PinWindow::setOpacity(float opacity, bool fineMode) {
    const float clamped = std::clamp(opacity, PinZoomPolicy::kMinOpacity, PinZoomPolicy::kMaxOpacity);
    const bool changed = std::abs(clamped - m_opacity) > 0.001f;
    m_opacity = clamped;
    applyLayeredOpacity();
    if (changed && m_hwnd && IsWindowVisible(m_hwnd) && !m_folded) {
        const wchar_t* finePrefix = tools3000::core::trWCstrFor(tools3000::core::isUiLanguageChinese(), L"微调", L"Fine");
        const float curW = static_cast<float>((std::max)(1, static_cast<int>(std::llround(static_cast<double>(m_origWidth) * m_scale))));
        showTransientHudBadge(
            PinZoomPolicy::formatPinOpacityHudText(m_opacity, fineMode, curW, m_dpiScale, finePrefix),
            fineMode ? 1000u : 800u,
            /*triggerInvalidate=*/false);
        if (m_zoomStageActive && m_zoomStage && m_zoomStage->isActive()) {
            renderCurrentZoomStageFrame();
        } else {
            render();
        }
    }
    if (changed) PinSessionStore::instance().scheduleSave();
}

void PinWindow::setClickThrough(bool enable) {
    if (!m_hwnd) return;
    endResizeDrag();
    if (m_zoomAnimating || m_zoomStageActive) {
        stopZoomAnimation(true);
    }
    LONG_PTR ex = GetWindowLongPtrW(m_hwnd, GWL_EXSTYLE);
    if (enable) ex |= WS_EX_TRANSPARENT;
    else        ex &= ~static_cast<LONG_PTR>(WS_EX_TRANSPARENT);
    SetWindowLongPtrW(m_hwnd, GWL_EXSTYLE, ex);
    m_clickThrough = enable;
    if (!enable) {
        SetWindowPos(m_hwnd, m_alwaysOnTop ? HWND_TOPMOST : HWND_NOTOPMOST,
                     0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
    }
    applyLayeredOpacity();
    render();
    syncPinZOrderPool(enable ? nullptr : m_hwnd);
    PinSessionStore::instance().scheduleSave();
    LOG_INFO("贴图鼠标穿透: {}", enable ? "开启" : "关闭");
    const bool isZh = tools3000::core::isUiLanguageChinese();
    tools3000::core::EventBus::instance().publish(
        tools3000::core::ShowToastEvent{
            enable
                ? std::wstring(tools3000::core::trWCstrFor(isZh, L"贴图已开启鼠标穿透 (按 F4 或悬浮按 Ctrl+Alt+Shift+X 恢复)", L"Click-through enabled (F4 or Ctrl+Alt+Shift+X to restore)"))
                : std::wstring(tools3000::core::trWCstrFor(isZh, L"贴图已退出鼠标穿透模式", L"Click-through disabled"))});
}

bool PinWindow::toggleClickThroughUnderCursor() {
    POINT pt;
    GetCursorPos(&pt);
    // 倒序遍历（后创建的视为更上层）：找到光标矩形命中的贴图并切换其穿透态
    for (auto it = s_instances.rbegin(); it != s_instances.rend(); ++it) {
        auto& pin = *it;
        if (!pin || !pin->m_hwnd) continue;
        RECT rc;
        if (GetWindowRect(pin->m_hwnd, &rc) && PtInRect(&rc, pt)) {
            pin->setClickThrough(!pin->m_clickThrough);
            return true;
        }
    }
    // 兜底容错：如果光标未直接命中贴图，但存在处于穿透状态的贴图，恢复最近一个穿透贴图
    for (auto it = s_instances.rbegin(); it != s_instances.rend(); ++it) {
        auto& pin = *it;
        if (pin && pin->m_hwnd && pin->m_clickThrough) {
            pin->setClickThrough(false);
            return true;
        }
    }
    return false;
}

void PinWindow::cancelAllClickThrough() {
    for (auto& pin : s_instances) {
        if (pin && pin->m_hwnd && pin->m_clickThrough) {
            pin->setClickThrough(false);
        }
    }
}

// 将 cv::Mat 以标准底向上 CF_DIB 与 PNG 写入剪贴板（贴图外发复制出口自动按配置压印企业/品牌水印，不影响内存原图 OCR）
namespace pin_detail {
bool copyImageToClipboard(const cv::Mat& image, HWND ownerHwnd) {
    if (image.empty()) return false;
    const cv::Mat exported = WatermarkRenderer::applyGlobalCaptureWatermarkIfEnabled(image);
    return ClipboardUtils::copyImageToClipboard(exported, L"", ownerHwnd);
}

bool savePinnedImage(HWND owner, const cv::Mat& image, std::string_view noteUtf8) {
    if (image.empty()) return false;
    const bool zh = tools3000::core::isUiLanguageChinese();

    auto& cfg = tools3000::core::ConfigManager::instance();
    const std::wstring defaultName = tools3000::core::WinUtils::utf8ToWstring(
        PinFileNamingPolicy::buildPinExportFilename(
            noteUtf8,
            cfg.get<std::string>("/capture/saveAsFilenameTemplate", "Tools3000_{datetime}"),
            cfg.get<std::string>("/capture/filenameTemplate", "Tools3000_{datetime}"),
            "Tools3000", "png"));

    tools3000::core::FileDialogRequest req;
    req.mode = tools3000::core::FileDialogMode::SaveFile;
    req.ownerHwnd = owner;
    req.defaultExtension = L"png";
    req.defaultFileName = defaultName;
    req.initialDirectory = resolveConfiguredCaptureSaveDirectory();
    req.filters = {
        {tools3000::core::trWCstrFor(zh, L"PNG 图片 (*.png)", L"PNG Image (*.png)"), L"*.png"},
        {tools3000::core::trWCstrFor(zh, L"JPEG 图片 (*.jpg;*.jpeg)", L"JPEG Image (*.jpg;*.jpeg)"), L"*.jpg;*.jpeg"},
        {tools3000::core::trWCstrFor(zh, L"WebP 图片 (*.webp)", L"WebP Image (*.webp)"), L"*.webp"},
        {tools3000::core::trWCstrFor(zh, L"BMP 图片 (*.bmp)", L"BMP Image (*.bmp)"), L"*.bmp"},
    };
    const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
    if (dlgRes.cancelled) return false;
    if (!dlgRes.accepted || dlgRes.selectedPath.empty()) {
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ShowToastEvent{tools3000::core::trWCstrFor(zh, L"无法打开保存对话框", L"Unable to open save dialog")});
        return false;
    }

    std::filesystem::path path = dlgRes.selectedPath;

    std::wstring ext = path.extension().wstring();
    std::transform(ext.begin(), ext.end(), ext.begin(),
                   [](wchar_t ch) { return static_cast<wchar_t>(std::towlower(ch)); });
    if (ext.empty()) {
        const wchar_t* chosenExt = (dlgRes.selectedFilterIndex == 2) ? L".jpg"
                                 : (dlgRes.selectedFilterIndex == 3) ? L".webp"
                                 : (dlgRes.selectedFilterIndex == 4) ? L".bmp" : L".png";
        path += chosenExt;
        ext = chosenExt;
    }
    if (ext == L".jpeg") ext = L".jpg";
    const std::string encodeExt = tools3000::core::WinUtils::wstringToUtf8(ext);
    const bool supported = encodeExt == ".png" || encodeExt == ".jpg" ||
                           encodeExt == ".webp" || encodeExt == ".bmp";
    if (!supported) {
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ShowToastEvent{tools3000::core::trWCstrFor(zh, L"不支持该图片格式", L"Unsupported image format")});
        return false;
    }

    try {
        const cv::Mat exported = WatermarkRenderer::applyGlobalCaptureWatermarkIfEnabled(image);
        std::vector<uchar> encoded;
        std::vector<int> params;
        if (encodeExt == ".jpg") params = {cv::IMWRITE_JPEG_QUALITY, 95};
        else if (encodeExt == ".webp") params = {cv::IMWRITE_WEBP_QUALITY, 95};
        if (!cv::imencode(encodeExt, exported, encoded, params)) return false;

        std::ofstream file(path, std::ios::binary | std::ios::trunc);
        file.write(reinterpret_cast<const char*>(encoded.data()),
                   static_cast<std::streamsize>(encoded.size()));
        if (!file) throw std::runtime_error("write failed");
        LOG_INFO("贴图已保存: {}", tools3000::core::WinUtils::wstringToUtf8(path.wstring()));
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ShowToastEvent{tools3000::core::trWCstrFor(zh, L"贴图已保存", L"Pinned image saved")});
        return true;
    } catch (const std::exception& e) {
        LOG_ERROR("贴图保存失败: {}", e.what());
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ShowToastEvent{tools3000::core::trWCstrFor(zh, L"贴图保存失败", L"Failed to save pinned image")});
        return false;
    }
}

} // namespace pin_detail

void PinWindow::releaseZoomStage() noexcept {
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdZoomStageIdleRelease);
    }
    const bool wasStageActive = m_zoomStageActive;
    m_zoomStageActive = false;
    if (m_zoomStage) {
        m_zoomStage->destroy();
        m_zoomStage.reset();
    }
    if (wasStageActive && m_hwnd && IsWindow(m_hwnd)) {
        applyLayeredOpacity();
    }
}

void PinWindow::invalidateZoomStageTexture() noexcept {
    ++m_displayImageGeneration;
    if (m_zoomStageActive || m_zoomAnimating) {
        stopZoomAnimation(false);
    }
    if (m_zoomStage) {
        m_zoomStage->invalidateUploadedImage();
    }
}

void PinWindow::renderCurrentZoomStageFrame() {
    if (!m_zoomStageActive || !m_zoomStage || !m_zoomStage->isActive() || !m_hwnd) {
        return;
    }
    constexpr double kMaxSafeWindowDim = 32000.0;
    const double curW = std::clamp(static_cast<double>(m_origWidth) * m_zoomCurScale, 1.0, kMaxSafeWindowDim);
    const double curH = std::clamp(static_cast<double>(m_origHeight) * m_zoomCurScale, 1.0, kMaxSafeWindowDim);

    PinZoomStageFrameParams frame{};
    frame.drawLeft = m_zoomCurLeft;
    frame.drawTop = m_zoomCurTop;
    frame.drawWidth = curW;
    frame.drawHeight = curH;
    frame.scale = static_cast<float>(m_zoomCurScale);
    frame.opacity = m_opacity;
    frame.cardCornerRadius = m_cardCornerRadius;
    frame.dpiScale = tools3000::core::WinUtils::getUiScale(m_hwnd);
    m_dpiScale = frame.dpiScale;
    frame.focused = m_focused;
    frame.clickThrough = m_clickThrough;
    frame.showShadow = m_showShadow;
    frame.groupId = m_groupId;
    frame.ownerHwnd = m_hwnd;
    frame.badgeText = activeHudBadgeText();
    if (frame.badgeText.empty()) {
        const wchar_t* finePrefix = tools3000::core::trWCstrFor(tools3000::core::isUiLanguageChinese(), L"微调", L"Fine");
        frame.badgeText = PinZoomPolicy::formatPinZoomHudText(
            m_zoomCurScale, m_origWidth, m_origHeight, m_zoomFineMode, static_cast<float>(curW), m_dpiScale, finePrefix);
    }

    if (!m_zoomStage->renderFrame(frame)) {
        // GPU 提交异常或设备丢失：无缝降级至优化传统路径，绝不黑屏或卡死
        m_zoomStageActive = false;
        releaseZoomStage();
        applyLayeredOpacity();
        if (m_zoomAnimating && m_hwnd && IsWindow(m_hwnd)) {
            SetTimer(m_hwnd, kTimerIdZoomAnim, 4, nullptr);
            applyScaleAtAnchor(
                m_scale,
                POINT{static_cast<LONG>(std::llround(m_zoomAnchorX)),
                      static_cast<LONG>(std::llround(m_zoomAnchorY))},
                static_cast<float>(m_zoomAnchorRelX),
                static_cast<float>(m_zoomAnchorRelY),
                /*finalFrame=*/false);
        }
    }
}

bool PinWindow::startOrUpdateZoomStage(const RECT& currentPinRect, double initialDt) {
    if (!m_hwnd || !IsWindow(m_hwnd) || m_folded) return false;
    const cv::Mat& displayImg = activeDisplayImage();
    if (displayImg.empty()) return false;

    constexpr double kZoomDamping = 16.5;
    constexpr double kLogConvergeEps = 0.0018;
    constexpr double kMinScale = 0.1;
    constexpr double kMaxScale = 5.0;
    constexpr double kMaxSafeWindowDim = 32000.0;

    // 预估目标尺寸包围盒，用于多屏跨屏缩放时分配安全舞台区域
    const double targetW = std::clamp(static_cast<double>(m_origWidth) * m_zoomTargetScale, 1.0, kMaxSafeWindowDim);
    const double targetH = std::clamp(static_cast<double>(m_origHeight) * m_zoomTargetScale, 1.0, kMaxSafeWindowDim);
    const int projLeft = static_cast<int>(std::llround(m_zoomAnchorX - targetW * m_zoomAnchorRelX));
    const int projTop = static_cast<int>(std::llround(m_zoomAnchorY - targetH * m_zoomAnchorRelY));
    const RECT projectedTargetRect{
        projLeft, projTop,
        projLeft + static_cast<int>(std::llround(targetW)),
        projTop + static_cast<int>(std::llround(targetH))
    };

    if (!m_zoomStage) {
        m_zoomStage = std::make_unique<PinZoomStage>();
        std::weak_ptr<PinWindow> weakSelf;
        try {
            weakSelf = shared_from_this();
        } catch (const std::bad_weak_ptr&) {
            // 理论上总由 shared_ptr 持有
        }
        PinZoomStageCallbacks cbs{};
        cbs.onVSyncTick = [weakSelf]() {
            if (auto locked = weakSelf.lock(); locked && locked->isAlive()) {
                locked->stepZoomAnimation();
            }
        };
        cbs.onMouseWheel = [weakSelf](WPARAM wParam, LPARAM lParam) {
            if (auto locked = weakSelf.lock(); locked && locked->isAlive()) {
                locked->handleMouseWheel(wParam, lParam);
            }
        };
        cbs.onInterruptMouse = [weakSelf](UINT msg, WPARAM wParam, POINT screenPt) {
            if (auto locked = weakSelf.lock(); locked && locked->isAlive()) {
                locked->handleZoomStageMouseInterrupt(msg, wParam, screenPt);
            }
        };
        cbs.onDisplayChanged = [weakSelf]() {
            if (auto locked = weakSelf.lock(); locked && locked->isAlive()) {
                locked->stopZoomAnimation(true);
                locked->releaseZoomStage();
            }
        };
        m_zoomStage->setCallbacks(std::move(cbs));
    }

    HMONITOR mon = MonitorFromWindow(m_hwnd, MONITOR_DEFAULTTONEAREST);
    if (!m_zoomStage->prepare(displayImg, m_displayImageGeneration, currentPinRect, projectedTargetRect, mon)) {
        releaseZoomStage();
        return false;
    }

    // 零起手延迟：直接以首帧周期推进第一步对数阻尼并作为舞台首帧提交
    const double refreshHz = static_cast<double>((std::max)(60u, m_zoomStage->refreshHz()));
    const double firstDt = std::clamp(initialDt > 0.0 ? initialDt : (1.0 / refreshHz), 0.004, 0.016);
    const double logCur = std::log((std::max)(0.05, m_zoomCurScale));
    const double logDst = std::log((std::max)(0.05, m_zoomTargetScale));
    const double logDiff = logDst - logCur;

    if (std::abs(logDiff) <= kLogConvergeEps) {
        finishZoomAnimationAtScale(m_zoomTargetScale, /*updateHudBadge=*/true);
        return true;
    }

    const double alpha = 1.0 - std::exp(-firstDt * kZoomDamping);
    const double nextScale = std::clamp(std::exp(logCur + logDiff * alpha), kMinScale, kMaxScale);
    const double nextW = std::clamp(static_cast<double>(m_origWidth) * nextScale, 1.0, kMaxSafeWindowDim);
    const double nextH = std::clamp(static_cast<double>(m_origHeight) * nextScale, 1.0, kMaxSafeWindowDim);
    const double nextLeft = m_zoomAnchorX - nextW * m_zoomAnchorRelX;
    const double nextTop = m_zoomAnchorY - nextH * m_zoomAnchorRelY;

    m_zoomCurScale = nextScale;
    m_zoomCurLeft = nextLeft;
    m_zoomCurTop = nextTop;
    m_scale = static_cast<float>(nextScale);

    const wchar_t* finePrefix = tools3000::core::trWCstrFor(tools3000::core::isUiLanguageChinese(), L"微调", L"Fine");
    const float hudDpi = tools3000::core::WinUtils::getUiScale(m_hwnd);
    m_dpiScale = hudDpi;
    const std::wstring pctText = PinZoomPolicy::formatPinZoomHudText(
        m_zoomCurScale, m_origWidth, m_origHeight, m_zoomFineMode, static_cast<float>(nextW), hudDpi, finePrefix);
    m_hudBadgeText = pctText;
    m_hudBadgeUntilTick = GetTickCount64() + (m_zoomFineMode ? 1000ULL : 800ULL);

    PinZoomStageFrameParams firstFrame{};
    firstFrame.drawLeft = nextLeft;
    firstFrame.drawTop = nextTop;
    firstFrame.drawWidth = nextW;
    firstFrame.drawHeight = nextH;
    firstFrame.scale = m_scale;
    firstFrame.opacity = m_opacity;
    firstFrame.cardCornerRadius = m_cardCornerRadius;
    firstFrame.dpiScale = hudDpi;
    firstFrame.focused = m_focused;
    firstFrame.clickThrough = m_clickThrough;
    firstFrame.showShadow = m_showShadow;
    firstFrame.groupId = m_groupId;
    firstFrame.ownerHwnd = m_hwnd;
    firstFrame.badgeText = pctText;

    if (!m_zoomStage->beginSession(firstFrame)) {
        releaseZoomStage();
        return false;
    }

    // 舞台首帧已提交并置顶显现：立即将原 PinWindow 视觉隐身但完整保留焦点与可见标志，同时隐藏外置装饰防缩放期间静止残留
    m_zoomStageActive = true;
    PinFloatingBarWindow::instance().hideIfOwnedBy(m_hwnd);
    PinNoteCaptionWindow::instance().hideIfOwnedBy(m_hwnd);
    PinBorderChromeWindow::instance().hideIfOwnedBy(m_hwnd);
    applyLayeredOpacity();
    return true;
}

void PinWindow::handleMouseWheel(WPARAM wParam, LPARAM lParam) {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    focusWindowPreserveZOrder();
    const int delta = GET_WHEEL_DELTA_WPARAM(wParam);
    const bool ctrl = (LOWORD(wParam) & MK_CONTROL) != 0 || ((GetKeyState(VK_CONTROL) & 0x8000) != 0);
    const bool shift = (LOWORD(wParam) & MK_SHIFT) != 0 || ((GetKeyState(VK_SHIFT) & 0x8000) != 0);
    const bool alt = ((GetKeyState(VK_MENU) & 0x8000) != 0);

    if (ctrl || shift) {
        // Ctrl/Shift + 滚轮：5% 调节透明度；叠加 Alt 自动进入 1% 精细微调 (#393)
        setOpacity(PinZoomPolicy::computePinWheelOpacityTarget(m_opacity, delta, alt), alt);
        return;
    }

    POINT candidatePt{};
    bool hasCandidate = false;
    if (lParam != 0) {
        candidatePt.x = static_cast<int>(static_cast<short>(LOWORD(lParam)));
        candidatePt.y = static_cast<int>(static_cast<short>(HIWORD(lParam)));
        hasCandidate = true;
    } else if (GetCursorPos(&candidatePt)) {
        hasCandidate = true;
    }
    handleZoomWheel(delta, candidatePt, hasCandidate, alt);
}

void PinWindow::handleZoomWheel(int delta, POINT cursorScreenPt, bool hasCursorPt, bool fineMode) {
    if (!m_hwnd || !IsWindow(m_hwnd) || m_folded || delta == 0 || m_origWidth <= 0 || m_origHeight <= 0) {
        return;
    }

    constexpr double kMaxSafeWindowDim = 32000.0;

    // 保证全桌面同一时刻至多 1 张贴图占用硬件缩放舞台，避免多舞台互挡或显存倍增
    for (const auto& other : s_instances) {
        if (other && other.get() != this && (other->m_zoomAnimating || other->m_zoomStageActive)) {
            other->stopZoomAnimation(true);
        }
    }

    const double baseScale = m_zoomAnimating ? m_zoomTargetScale : static_cast<double>(m_scale);
    const auto zoomRes = PinZoomPolicy::computePinWheelZoomTarget(baseScale, delta, fineMode, m_origWidth, m_origHeight);
    const double newTarget = zoomRes.targetScale;
    m_zoomFineMode = zoomRes.fineMode;

    const double activeScale = m_zoomAnimating ? m_zoomCurScale : static_cast<double>(m_scale);
    if (std::abs(newTarget - activeScale) <= 0.0004 && std::abs(newTarget - baseScale) <= 0.0004) {
        return;
    }

    RECT curPinWinRc{};
    GetWindowRect(m_hwnd, &curPinWinRc);
    double curLeft = 0.0;
    double curTop = 0.0;
    double curW = 1.0;
    double curH = 1.0;

    if (!m_zoomAnimating) {
        m_zoomCurScale = static_cast<double>(m_scale);
        curLeft = static_cast<double>(curPinWinRc.left);
        curTop = static_cast<double>(curPinWinRc.top);
        curW = (std::max)(1.0, static_cast<double>(curPinWinRc.right - curPinWinRc.left));
        curH = (std::max)(1.0, static_cast<double>(curPinWinRc.bottom - curPinWinRc.top));
        m_zoomCurLeft = curLeft;
        m_zoomCurTop = curTop;
    } else {
        // 动画进行中严格使用高精度浮点矩形，杜绝整数四舍五入引发连滚漂移
        curLeft = m_zoomCurLeft;
        curTop = m_zoomCurTop;
        curW = std::clamp(static_cast<double>(m_origWidth) * m_zoomCurScale, 1.0, kMaxSafeWindowDim);
        curH = std::clamp(static_cast<double>(m_origHeight) * m_zoomCurScale, 1.0, kMaxSafeWindowDim);
    }

    // 锚点零漂移与零跳变规则：
    // - 原地快速连滚（光标移动 <= 1px）：保持原有浮点 (anchorX, anchorY, relX, relY) 0.000px 漂移；
    // - 滚轮中途光标移至新点：由当前浮点矩形反算新 (relX, relY)，确保画面 0.000px 零跳变。
    const bool keepExistingAnchor =
        m_zoomAnimating && hasCursorPt &&
        std::abs(static_cast<double>(cursorScreenPt.x) - m_zoomAnchorX) <= 1.0 &&
        std::abs(static_cast<double>(cursorScreenPt.y) - m_zoomAnchorY) <= 1.0;

    if (!keepExistingAnchor) {
        const double cx = static_cast<double>(cursorScreenPt.x);
        const double cy = static_cast<double>(cursorScreenPt.y);
        if (hasCursorPt &&
            cx >= curLeft && cx <= curLeft + curW &&
            cy >= curTop && cy <= curTop + curH) {
            m_zoomAnchorX = cx;
            m_zoomAnchorY = cy;
            m_zoomAnchorRelX = (cx - curLeft) / curW;
            m_zoomAnchorRelY = (cy - curTop) / curH;
        } else {
            m_zoomAnchorX = curLeft + curW * 0.5;
            m_zoomAnchorY = curTop + curH * 0.5;
            m_zoomAnchorRelX = 0.5;
            m_zoomAnchorRelY = 0.5;
        }
    }

    m_zoomTargetScale = newTarget;
    KillTimer(m_hwnd, kTimerIdZoomStageIdleRelease);

    if (!m_zoomTimerPeriod) {
        m_zoomTimerPeriod = std::make_unique<ScopedHighResTimerPeriod>();
    }
    m_zoomTimerPeriod->acquire();

    const bool startingAnim = !m_zoomAnimating;
    m_zoomAnimating = true;

    if (startingAnim) {
        if (startOrUpdateZoomStage(curPinWinRc, 0.008)) {
            // 在舞台设备初始化与首帧提交完成后再记录 QPC，防止冷启动建设备耗时混入第 2 帧 dt
            LARGE_INTEGER postInitQpc{};
            QueryPerformanceCounter(&postInitQpc);
            m_zoomLastQpc = postInitQpc.QuadPart;
            return;
        }

        // 健壮降级兜底路径（无 DComp/D3D11 时）
        m_zoomLastQpc = 0;
        SetTimer(m_hwnd, kTimerIdZoomAnim, 4, nullptr);
        stepZoomAnimation();
    } else if (m_zoomStageActive && m_zoomStage && m_zoomStage->isActive()) {
        // 连续滚轮中：距上一帧已超半帧周期时立即补推一帧，手感跟手度拉满
        LARGE_INTEGER nowQpc{}, freqQpc{};
        QueryPerformanceCounter(&nowQpc);
        QueryPerformanceFrequency(&freqQpc);
        if (m_zoomLastQpc > 0 && freqQpc.QuadPart > 0) {
            const double sinceLast = static_cast<double>(nowQpc.QuadPart - m_zoomLastQpc) /
                                     static_cast<double>(freqQpc.QuadPart);
            const double halfFrame = 0.5 / static_cast<double>((std::max)(60u, m_zoomStage->refreshHz()));
            if (sinceLast >= halfFrame) {
                stepZoomAnimation();
            }
        }
    }
}

void PinWindow::handleZoomStageMouseInterrupt(UINT msg, WPARAM wParam, POINT screenPt) {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    if (m_zoomAnimating || m_zoomStageActive) {
        stopZoomAnimation(/*renderFinalSharpness=*/true, /*snapToTarget=*/false);
    }
    if (msg == WM_LBUTTONDOWN || msg == WM_LBUTTONDBLCLK || msg == WM_MBUTTONUP) {
        POINT clientPt = screenPt;
        ScreenToClient(m_hwnd, &clientPt);
        SendMessageW(m_hwnd, msg, wParam, MAKELPARAM(clientPt.x, clientPt.y));
    }
}

void PinWindow::finishZoomAnimationAtScale(double finalScale, bool updateHudBadge) {
    const bool wasStageActive = m_zoomStageActive;
    m_zoomAnimating = false;
    m_zoomStageActive = false;
    m_zoomLastQpc = 0;

    if (m_zoomTimerPeriod) {
        m_zoomTimerPeriod->release();
    }
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdZoomAnim);
    }

    if (!m_hwnd || !IsWindow(m_hwnd) || m_folded) {
        if (m_zoomStage) {
            m_zoomStage->hideKeepWarm();
        }
        return;
    }

    constexpr int64_t kMaxSafeWindowDim = 32000;
    const double clamped = std::clamp(finalScale, 0.1, 5.0);
    const int64_t scaledW64 = std::clamp(
        static_cast<int64_t>(std::llround(static_cast<double>(m_origWidth) * clamped)),
        int64_t{1}, kMaxSafeWindowDim);
    const int64_t scaledH64 = std::clamp(
        static_cast<int64_t>(std::llround(static_cast<double>(m_origHeight) * clamped)),
        int64_t{1}, kMaxSafeWindowDim);
    const int finalW = static_cast<int>(scaledW64);
    const int finalH = static_cast<int>(scaledH64);
    const int finalLeft = static_cast<int>(std::llround(m_zoomAnchorX - static_cast<double>(finalW) * m_zoomAnchorRelX));
    const int finalTop = static_cast<int>(std::llround(m_zoomAnchorY - static_cast<double>(finalH) * m_zoomAnchorRelY));

    m_zoomCurScale = clamped;
    m_zoomTargetScale = clamped;
    m_zoomCurLeft = static_cast<double>(finalLeft);
    m_zoomCurTop = static_cast<double>(finalTop);
    m_scale = static_cast<float>(clamped);

    // 1. 原 PinWindow 此时仍为视觉隐身（若由舞台接管）：一次性落位（不带 SWP_NOREDRAW 以同步刷新 CS_DROPSHADOW）+ 圆角 + Resize + HIGH_QUALITY_CUBIC 终帧绘制
    SetWindowPos(
        m_hwnd, nullptr, finalLeft, finalTop, finalW, finalH,
        SWP_NOZORDER | SWP_NOACTIVATE);
    updateWindowCornerRegion();
    if (m_renderTarget) {
        m_renderTarget->SetDpi(96.0f, 96.0f);
        const UINT32 maxRt = (std::max)(256u, m_renderTarget->GetMaximumBitmapSize());
        const UINT32 rtW = (std::min)(static_cast<UINT32>((std::max)(1, finalW)), maxRt);
        const UINT32 rtH = (std::min)(static_cast<UINT32>((std::max)(1, finalH)), maxRt);
        const D2D1_SIZE_U curPx = m_renderTarget->GetPixelSize();
        if (curPx.width != rtW || curPx.height != rtH) {
            resizeRenderTarget(rtW, rtH);
        }
    }
    // 滚轮缩放动画收敛交回原窗口前，按终态分辨率同步升级/调整 D2D 纹理，杜绝放大后仍拉伸旧 LOD 模糊纹理
    syncUploadedTextureResolutionIfNeeded(finalW, finalH);
    if (updateHudBadge) {
        const wchar_t* finePrefix = tools3000::core::trWCstrFor(tools3000::core::isUiLanguageChinese(), L"微调", L"Fine");
        showTransientHudBadge(
            PinZoomPolicy::formatPinZoomHudText(clamped, m_origWidth, m_origHeight, m_zoomFineMode, static_cast<float>(finalW), m_dpiScale, finePrefix),
            m_zoomFineMode ? 1000u : 800u,
            /*triggerInvalidate=*/false);
    }
    render();

    // 2. 零闪烁原子交接：原 PinWindow 瞬时恢复真实不透明度，紧接着隐藏舞台并启动 2.5s 闲置自动回收
    if (wasStageActive) {
        applyLayeredOpacity();
        if (m_zoomStage) {
            m_zoomStage->hideKeepWarm();
        }
        SetTimer(m_hwnd, kTimerIdZoomStageIdleRelease, 2500, nullptr);
    }
    PinSessionStore::instance().scheduleSave();
}

void PinWindow::stopZoomAnimation(bool renderFinalSharpness, bool snapToTarget) {
    const bool wasAnimating = m_zoomAnimating;
    const bool wasStageActive = m_zoomStageActive;
    if (!wasAnimating && !wasStageActive) {
        if (m_zoomTimerPeriod) {
            m_zoomTimerPeriod->release();
        }
        return;
    }

    if (renderFinalSharpness && m_hwnd && IsWindow(m_hwnd) && !m_folded) {
        finishZoomAnimationAtScale(
            snapToTarget ? m_zoomTargetScale : m_zoomCurScale,
            /*updateHudBadge=*/true);
        return;
    }

    m_zoomAnimating = false;
    m_zoomStageActive = false;
    m_zoomLastQpc = 0;

    if (m_zoomTimerPeriod) {
        m_zoomTimerPeriod->release();
    }
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdZoomAnim);
    }

    if (wasStageActive) {
        if (m_hwnd && IsWindow(m_hwnd) && !m_folded && m_origWidth > 0 && m_origHeight > 0) {
            // 先把原窗口同步至舞台当前实时位置与尺寸，确保紧随其后的 rotate/toggleFold 等能读到精准坐标
            constexpr int64_t kMaxSafeWindowDim = 32000;
            const double clamped = std::clamp(m_zoomCurScale, 0.1, 5.0);
            const int curW = static_cast<int>(std::clamp(
                static_cast<int64_t>(std::llround(static_cast<double>(m_origWidth) * clamped)),
                int64_t{1}, kMaxSafeWindowDim));
            const int curH = static_cast<int>(std::clamp(
                static_cast<int64_t>(std::llround(static_cast<double>(m_origHeight) * clamped)),
                int64_t{1}, kMaxSafeWindowDim));
            const int curLeft = static_cast<int>(std::llround(m_zoomCurLeft));
            const int curTop = static_cast<int>(std::llround(m_zoomCurTop));
            m_scale = static_cast<float>(clamped);
            SetWindowPos(
                m_hwnd, nullptr, curLeft, curTop, curW, curH,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREDRAW);
            applyLayeredOpacity();
        }
        if (m_zoomStage) {
            m_zoomStage->hideKeepWarm();
        }
        if (m_hwnd && IsWindow(m_hwnd)) {
            SetTimer(m_hwnd, kTimerIdZoomStageIdleRelease, 2500, nullptr);
        }
    }
}

void PinWindow::syncUploadedTextureResolutionIfNeeded(int targetW, int targetH) {
    if (m_folded || m_uploadedBitmapWidth <= 0 || m_uploadedBitmapHeight <= 0 ||
        m_origWidth <= 0 || m_origHeight <= 0) {
        return;
    }
    const bool needsHigherRes = shouldUpgradePinUploadedTexture(
        m_origWidth, m_origHeight,
        m_uploadedBitmapWidth, m_uploadedBitmapHeight,
        targetW, targetH, m_scale);
    const bool canShrinkToLod = shouldDownscalePinToLod(
        m_origWidth, m_origHeight,
        m_uploadedBitmapWidth, m_uploadedBitmapHeight,
        m_scale);
    if (needsHigherRes || canShrinkToLod) {
        createRenderResources(activeDisplayImage());
    }
}

void PinWindow::applyScaleAtAnchor(
    float newScale,
    POINT anchorScreenPt,
    float relX,
    float relY,
    bool finalFrame) {
    if (!m_hwnd || !IsWindow(m_hwnd) || m_folded) return;
    constexpr int64_t kMaxSafeWindowDim = PinInteractionConstants::kMaxPinWindowDimension;
    const float minScale = (std::min)(PinInteractionConstants::kMinPinScale,
        static_cast<float>(kMaxSafeWindowDim) / (std::max)({1, m_origWidth, m_origHeight}));
    const float clamped = std::clamp(newScale, minScale, PinInteractionConstants::kMaxPinScale);
    const int64_t scaledW64 = std::clamp(
        static_cast<int64_t>(std::llround(static_cast<double>(m_origWidth) * clamped)),
        int64_t{1}, kMaxSafeWindowDim);
    const int64_t scaledH64 = std::clamp(
        static_cast<int64_t>(std::llround(static_cast<double>(m_origHeight) * clamped)),
        int64_t{1}, kMaxSafeWindowDim);
    const int newW = static_cast<int>(scaledW64);
    const int newH = static_cast<int>(scaledH64);

    const int newLeft = anchorScreenPt.x - static_cast<int>(std::llround(static_cast<double>(newW) * relX));
    const int newTop = anchorScreenPt.y - static_cast<int>(std::llround(static_cast<double>(newH) * relY));

    m_scale = clamped;
    SetWindowPos(
        m_hwnd, nullptr, newLeft, newTop, newW, newH,
        SWP_NOZORDER | SWP_NOACTIVATE | (finalFrame || m_resizeDrag.active() ? 0u : SWP_NOREDRAW));

    // A rounded card's window region clips any newly exposed pixels during a live drag.
    if (finalFrame || (m_resizeDrag.active() && m_cardCornerRadius > 0.5f)) {
        updateWindowCornerRegion();
    }
    if (m_renderTarget) {
        m_renderTarget->SetDpi(96.0f, 96.0f);
        const UINT32 maxRt = (std::max)(256u, m_renderTarget->GetMaximumBitmapSize());
        const UINT32 rtW = (std::min)(static_cast<UINT32>((std::max)(1, newW)), maxRt);
        const UINT32 rtH = (std::min)(static_cast<UINT32>((std::max)(1, newH)), maxRt);
        const D2D1_SIZE_U curPx = m_renderTarget->GetPixelSize();
        if (curPx.width != rtW || curPx.height != rtH) {
            resizeRenderTarget(rtW, rtH);
        }
    }
    if (finalFrame) {
        syncUploadedTextureResolutionIfNeeded(newW, newH);
    }
    // 消除双重重绘：triggerInvalidate=false，仅由下方单次 render() 呈现
    const bool fineHud = !m_resizeDrag.active() && m_zoomFineMode;
    const wchar_t* finePrefix = tools3000::core::trWCstrFor(tools3000::core::isUiLanguageChinese(), L"微调", L"Fine");
    showTransientHudBadge(
        PinZoomPolicy::formatPinZoomHudText(m_scale, m_origWidth, m_origHeight, fineHud, static_cast<float>(newW), m_dpiScale, finePrefix),
        fineHud ? 1000u : 800u,
        /*triggerInvalidate=*/false);
    render();
}

void PinWindow::stepZoomAnimation() {
    if (!m_zoomAnimating || !m_hwnd || !IsWindow(m_hwnd) || m_folded) {
        stopZoomAnimation(false);
        return;
    }

    constexpr double kZoomDamping = 16.5;
    constexpr double kLogConvergeEps = 0.0018;
    constexpr double kMinScale = 0.1;
    constexpr double kMaxScale = 5.0;
    constexpr double kMaxSafeWindowDim = 32000.0;

    LARGE_INTEGER nowQpc{}, freqQpc{};
    QueryPerformanceCounter(&nowQpc);
    QueryPerformanceFrequency(&freqQpc);
    double dt = 0.008;
    if (m_zoomLastQpc > 0 && freqQpc.QuadPart > 0) {
        const double rawDt = static_cast<double>(nowQpc.QuadPart - m_zoomLastQpc) /
                             static_cast<double>(freqQpc.QuadPart);
        dt = std::clamp(rawDt, 0.0005, 0.045);
    }
    m_zoomLastQpc = nowQpc.QuadPart;

    // 对数空间指数阻尼平滑：放大到 500% 与缩小到 10% 视觉变焦速率绝对恒定匀称
    const double logCur = std::log((std::max)(0.05, m_zoomCurScale));
    const double logDst = std::log((std::max)(0.05, m_zoomTargetScale));
    const double logDiff = logDst - logCur;
    if (std::abs(logDiff) <= kLogConvergeEps) {
        finishZoomAnimationAtScale(m_zoomTargetScale, /*updateHudBadge=*/true);
        return;
    }

    const double alpha = 1.0 - std::exp(-dt * kZoomDamping);
    const double nextScale = std::clamp(std::exp(logCur + logDiff * alpha), kMinScale, kMaxScale);
    const double nextW = std::clamp(static_cast<double>(m_origWidth) * nextScale, 1.0, kMaxSafeWindowDim);
    const double nextH = std::clamp(static_cast<double>(m_origHeight) * nextScale, 1.0, kMaxSafeWindowDim);
    const double nextLeft = m_zoomAnchorX - nextW * m_zoomAnchorRelX;
    const double nextTop = m_zoomAnchorY - nextH * m_zoomAnchorRelY;

    m_zoomCurScale = nextScale;
    m_zoomCurLeft = nextLeft;
    m_zoomCurTop = nextTop;
    m_scale = static_cast<float>(nextScale);

    if (m_zoomStageActive && m_zoomStage && m_zoomStage->isActive()) {
        const wchar_t* finePrefix = tools3000::core::trWCstrFor(tools3000::core::isUiLanguageChinese(), L"微调", L"Fine");
        m_hudBadgeText = PinZoomPolicy::formatPinZoomHudText(
            nextScale, m_origWidth, m_origHeight, m_zoomFineMode, static_cast<float>(nextW), m_dpiScale, finePrefix);
        m_hudBadgeUntilTick = GetTickCount64() + (m_zoomFineMode ? 1000ULL : 800ULL);
        renderCurrentZoomStageFrame();
        return;
    }

    applyScaleAtAnchor(
        m_scale,
        POINT{static_cast<LONG>(std::llround(m_zoomAnchorX)),
              static_cast<LONG>(std::llround(m_zoomAnchorY))},
        static_cast<float>(m_zoomAnchorRelX),
        static_cast<float>(m_zoomAnchorRelY),
        /*finalFrame=*/false);
}

void PinWindow::setScale(float scale, bool fineMode) {
    stopZoomAnimation(false);
    const float clamped = std::clamp(scale, static_cast<float>(PinZoomPolicy::kMinScale), static_cast<float>(PinZoomPolicy::kMaxScale));
    const bool changed = std::abs(clamped - m_scale) > 0.0005f;
    m_scale = clamped;
    m_zoomCurScale = static_cast<double>(clamped);
    m_zoomTargetScale = static_cast<double>(clamped);
    m_zoomFineMode = fineMode;
    if (m_hwnd) {
        if (m_folded) {
            return;
        }
        int w = (std::max)(1, static_cast<int>(std::llround(static_cast<double>(m_origWidth) * m_scale)));
        int h = (std::max)(1, static_cast<int>(std::llround(static_cast<double>(m_origHeight) * m_scale)));
        SetWindowPos(m_hwnd, nullptr, 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
        updateWindowCornerRegion();

        resizeRenderTarget(w, h);
        syncUploadedTextureResolutionIfNeeded(w, h);
        if (changed && IsWindowVisible(m_hwnd)) {
            const wchar_t* finePrefix = tools3000::core::trWCstrFor(tools3000::core::isUiLanguageChinese(), L"微调", L"Fine");
            showTransientHudBadge(
                PinZoomPolicy::formatPinZoomHudText(m_scale, m_origWidth, m_origHeight, fineMode, static_cast<float>(w), m_dpiScale, finePrefix),
                fineMode ? 1000u : 800u,
                /*triggerInvalidate=*/false);
        }
        render();
    }
    if (changed) PinSessionStore::instance().scheduleSave();
}

void PinWindow::rotate(int angleDeg) {
    if (!m_hwnd) return;
    ensureImagesMaterialized();
    if (m_sourceImage.empty()) return;
    if (PinInputController::normalizeRightAngleDegrees(angleDeg) == 0) return;
    stopZoomAnimation(false);
    clearTranslationState();

    RECT baseRect{};
    GetWindowRect(m_hwnd, &baseRect);
    if (m_folded) {
        const int prevW = (std::max)(1, static_cast<int>(m_origWidth * m_scale));
        const int prevH = (std::max)(1, static_cast<int>(m_origHeight * m_scale));
        baseRect.right = baseRect.left + prevW;
        baseRect.bottom = baseRect.top + prevH;
        m_folded = false;
    }

    const int prevOrigW = m_origWidth;
    const int prevOrigH = m_origHeight;
    const bool sharedCleanBase = (!m_cleanBaseImage.empty() && m_cleanBaseImage.data == m_sourceImage.data);
    if (!PinInputController::applyRotation(m_sourceImage, m_colorBackup, m_origWidth, m_origHeight, angleDeg)) {
        return;
    }
    if (!m_gifFrames.empty()) {
        for (auto& frame : m_gifFrames) {
            if (frame.empty()) continue;
            cv::Mat dummy;
            int fw = frame.cols;
            int fh = frame.rows;
            PinInputController::applyRotation(frame, dummy, fw, fh, angleDeg);
        }
        m_gifSourcePath.clear();
    }
    if (sharedCleanBase) {
        m_cleanBaseImage = m_sourceImage;
    } else if (!m_cleanBaseImage.empty()) {
        cv::Mat dummyBackup;
        int cleanW = m_cleanBaseImage.cols;
        int cleanH = m_cleanBaseImage.rows;
        PinInputController::applyRotation(m_cleanBaseImage, dummyBackup, cleanW, cleanH, angleDeg);
    }
    if (!m_markupElements.empty() && prevOrigW > 0 && prevOrigH > 0) {
        const int normDeg = PinInputController::normalizeRightAngleDegrees(angleDeg);
        auto rotPt = [&](cv::Point& pt) {
            const int px = pt.x;
            const int py = pt.y;
            if (normDeg == 90) {
                pt = {prevOrigH - 1 - py, px};
            } else if (normDeg == 180) {
                pt = {prevOrigW - 1 - px, prevOrigH - 1 - py};
            } else if (normDeg == 270) {
                pt = {py, prevOrigW - 1 - px};
            }
        };
        for (auto& el : m_markupElements) {
            rotPt(el.startPt);
            rotPt(el.endPt);
            for (auto& p : el.penPoints) rotPt(p);
            for (auto& rc : el.textSpans) {
                cv::Point c1(rc.x, rc.y);
                cv::Point c2(rc.x + rc.width, rc.y + rc.height);
                rotPt(c1);
                rotPt(c2);
                const int nx1 = (std::min)(c1.x, c2.x);
                const int ny1 = (std::min)(c1.y, c2.y);
                const int nx2 = (std::max)(c1.x, c2.x);
                const int ny2 = (std::max)(c1.y, c2.y);
                rc = cv::Rect(nx1, ny1, (std::max)(1, nx2 - nx1), (std::max)(1, ny2 - ny1));
            }
        }
    }
    m_pinUndoStack.clear();
    m_pinRedoStack.clear();
    m_ocrMarkupPreviewClean = false;

    {
        std::lock_guard<std::mutex> lock(m_ocrMutex);
        m_ocrBlocks.clear();
        m_selectedBlockIndices.clear();
        m_hoveredBlockIndex = -1;
        m_ocrReady = false;
    }
    invalidateOcrStateAndRefreshIfSelecting();

    const int w = (std::max)(1, static_cast<int>(m_origWidth * m_scale));
    const int h = (std::max)(1, static_cast<int>(m_origHeight * m_scale));
    HMONITOR mon = MonitorFromWindow(m_hwnd, MONITOR_DEFAULTTONEAREST);
    const RECT workArea = tools3000::core::dpi::workArea(mon);
    const RECT targetRect = PinInputController::calculateRotatedWindowRect(baseRect, w, h, workArea);
    m_unfoldedRect = targetRect;

    SetWindowPos(m_hwnd, nullptr,
                 targetRect.left, targetRect.top,
                 w, h,
                 SWP_NOZORDER | SWP_NOACTIVATE);
    updateWindowCornerRegion();
    createRenderResources(m_sourceImage);
    render();
    ++m_sessionContentRevision; PinSessionStore::instance().scheduleSave();
}

void PinWindow::flip(bool horizontal) {
    if (!m_hwnd) return;
    ensureImagesMaterialized();
    if (m_sourceImage.empty()) return;
    stopZoomAnimation(false);
    clearTranslationState();
    const bool sharedCleanBase = (!m_cleanBaseImage.empty() && m_cleanBaseImage.data == m_sourceImage.data);
    if (!PinInputController::applyFlip(m_sourceImage, m_colorBackup, horizontal)) {
        return;
    }
    if (!m_gifFrames.empty()) {
        for (auto& frame : m_gifFrames) {
            if (frame.empty()) continue;
            cv::Mat dummy;
            PinInputController::applyFlip(frame, dummy, horizontal);
        }
        m_gifSourcePath.clear();
    }
    if (sharedCleanBase) {
        m_cleanBaseImage = m_sourceImage;
    } else if (!m_cleanBaseImage.empty()) {
        cv::Mat dummyBackup;
        PinInputController::applyFlip(m_cleanBaseImage, dummyBackup, horizontal);
    }
    if (!m_markupElements.empty() && m_origWidth > 0 && m_origHeight > 0) {
        auto flipPt = [&](cv::Point& pt) {
            if (horizontal) pt.x = m_origWidth - 1 - pt.x;
            else pt.y = m_origHeight - 1 - pt.y;
        };
        for (auto& el : m_markupElements) {
            flipPt(el.startPt);
            flipPt(el.endPt);
            for (auto& p : el.penPoints) flipPt(p);
            for (auto& rc : el.textSpans) {
                if (horizontal) {
                    rc.x = m_origWidth - (rc.x + rc.width);
                } else {
                    rc.y = m_origHeight - (rc.y + rc.height);
                }
            }
        }
    }
    m_pinUndoStack.clear();
    m_pinRedoStack.clear();
    m_ocrMarkupPreviewClean = false;
    if (m_folded) {
        m_folded = false;
        RECT curRc{};
        GetWindowRect(m_hwnd, &curRc);
        const int w = (std::max)(1, static_cast<int>(m_origWidth * m_scale));
        const int h = (std::max)(1, static_cast<int>(m_origHeight * m_scale));
        HMONITOR mon = MonitorFromWindow(m_hwnd, MONITOR_DEFAULTTONEAREST);
        const RECT workArea = tools3000::core::dpi::workArea(mon);
        int posX = curRc.left;
        int posY = curRc.top;
        if (posX + w > workArea.right) posX = (std::max)(static_cast<int>(workArea.left), static_cast<int>(workArea.right - w));
        if (posY + h > workArea.bottom) posY = (std::max)(static_cast<int>(workArea.top), static_cast<int>(workArea.bottom - h));
        m_unfoldedRect = RECT{posX, posY, posX + w, posY + h};
        SetWindowPos(m_hwnd, nullptr, posX, posY, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    updateWindowCornerRegion();
    {
        std::lock_guard<std::mutex> lock(m_ocrMutex);
        m_ocrBlocks.clear();
        m_selectedBlockIndices.clear();
        m_hoveredBlockIndex = -1;
        m_ocrReady = false;
    }
    invalidateOcrStateAndRefreshIfSelecting();
    createRenderResources(m_sourceImage);
    render();
    ++m_sessionContentRevision; PinSessionStore::instance().scheduleSave();
}

void PinWindow::invertColors() {
    if (!m_hwnd) return;
    ensureImagesMaterialized();
    if (m_sourceImage.empty()) return;
    stopZoomAnimation(false);
    clearTranslationState();
    // COW 写前分离：防止原地像素反色污染共享的纯净底图 m_cleanBaseImage
    if (!m_cleanBaseImage.empty() && m_cleanBaseImage.data == m_sourceImage.data) {
        m_sourceImage = m_sourceImage.clone();
    }
    auto invertMat = [](cv::Mat& mat) {
        if (mat.channels() == 4) {
            std::vector<cv::Mat> channels;
            cv::split(mat, channels);
            channels[0] = 255 - channels[0];
            channels[1] = 255 - channels[1];
            channels[2] = 255 - channels[2];
            cv::merge(channels, mat);
        } else if (mat.channels() == 3) {
            mat = cv::Scalar(255, 255, 255) - mat;
        }
    };
    invertMat(m_sourceImage);
    if (!m_colorBackup.empty()) {
        invertMat(m_colorBackup);
    }
    m_inverted = !m_inverted;
    if (m_folded) {
        (void)prepareFoldPreviewCache(nullptr);
        (void)compressCpuImagesToCold();
    } else {
        createRenderResources(m_sourceImage);
    }
    render();
    PinSessionStore::instance().scheduleSave();
}

void PinWindow::toggleGrayscale() {
    if (!m_hwnd) return;
    ensureImagesMaterialized();
    if (m_sourceImage.empty()) return;
    stopZoomAnimation(false);
    clearTranslationState();
    if (!m_grayscale) {
        // COW 写前分离：防止原地灰度写回污染共享的纯净底图 m_cleanBaseImage
        if (!m_cleanBaseImage.empty() && m_cleanBaseImage.data == m_sourceImage.data) {
            m_sourceImage = m_sourceImage.clone();
        }
        m_colorBackup = m_sourceImage.clone();
        if (m_sourceImage.channels() == 4) {
            cv::Mat bgr, gray, grayBgra;
            cv::cvtColor(m_sourceImage, bgr, cv::COLOR_BGRA2BGR);
            cv::cvtColor(bgr, gray, cv::COLOR_BGR2GRAY);
            cv::cvtColor(gray, grayBgra, cv::COLOR_GRAY2BGRA);
            std::vector<cv::Mat> origChannels, grayChannels;
            cv::split(m_sourceImage, origChannels);
            cv::split(grayBgra, grayChannels);
            grayChannels[3] = origChannels[3];
            cv::merge(grayChannels, m_sourceImage);
        } else if (m_sourceImage.channels() == 3) {
            cv::Mat gray;
            cv::cvtColor(m_sourceImage, gray, cv::COLOR_BGR2GRAY);
            cv::cvtColor(gray, m_sourceImage, cv::COLOR_GRAY2BGR);
        }
        m_grayscale = true;
    } else {
        if (!m_colorBackup.empty()) {
            m_sourceImage = m_colorBackup.clone();
            m_colorBackup.release();
        }
        m_grayscale = false;
    }
    if (m_folded) {
        (void)prepareFoldPreviewCache(nullptr);
        (void)compressCpuImagesToCold();
    } else {
        createRenderResources(m_sourceImage);
    }
    render();
    PinSessionStore::instance().scheduleSave();
}

void PinWindow::resetScale() {
    setScale(1.0f);
}

POINT PinWindow::calculateMagneticSnap(HWND currentHwnd, POINT targetPos, int curW, int curH) {
    POINT res = targetPos;
    const HMONITOR monitor = MonitorFromPoint(targetPos, MONITOR_DEFAULTTONEAREST);
    const RECT work = tools3000::core::dpi::workArea(monitor);
    const float scale = tools3000::core::WinUtils::getUiScaleForMonitor(monitor);
    const int snapDist = tools3000::core::dpi::scaleMetric(12, scale);

    // 1. 吸附到当前显示器工作区四边
    if (std::abs(res.x - work.left) <= snapDist) res.x = work.left;
    else if (std::abs(res.x + curW - work.right) <= snapDist) res.x = work.right - curW;

    if (std::abs(res.y - work.top) <= snapDist) res.y = work.top;
    else if (std::abs(res.y + curH - work.bottom) <= snapDist) res.y = work.bottom - curH;

    // 2. 吸附到其他贴图窗口边缘
    for (const auto& pin : s_instances) {
        if (!pin || !pin->isAlive() || pin->m_hwnd == currentHwnd) continue;
        if (!IsWindowVisible(pin->m_hwnd)) continue;

        RECT otherRc{};
        GetWindowRect(pin->m_hwnd, &otherRc);

        // X 轴吸附：左对齐、右对齐、左贴右、右贴左
        if (std::abs(res.x - otherRc.left) <= snapDist) {
            res.x = otherRc.left;
        } else if (std::abs(res.x + curW - otherRc.right) <= snapDist) {
            res.x = otherRc.right - curW;
        } else if (std::abs(res.x - otherRc.right) <= snapDist) {
            res.x = otherRc.right;
        } else if (std::abs(res.x + curW - otherRc.left) <= snapDist) {
            res.x = otherRc.left - curW;
        }

        // Y 轴吸附：顶对齐、底对齐、顶贴底、底贴顶
        if (std::abs(res.y - otherRc.top) <= snapDist) {
            res.y = otherRc.top;
        } else if (std::abs(res.y + curH - otherRc.bottom) <= snapDist) {
            res.y = otherRc.bottom - curH;
        } else if (std::abs(res.y - otherRc.bottom) <= snapDist) {
            res.y = otherRc.bottom;
        } else if (std::abs(res.y + curH - otherRc.top) <= snapDist) {
            res.y = otherRc.top - curH;
        }
    }

    return res;
}

// ─────────────────────────────────────────────────────────────────────────────
// 剪贴板贴图（图像 / 文本 / 颜色 → 浮空贴图）
// ─────────────────────────────────────────────────────────────────────────────

// 解析 #RGB / #RRGGBB / #RRGGBBAA 文本为 BGR 颜色（委托至 PinPasteCoordinator 单一事实源）
bool PinWindow::parseHexColor(const std::wstring& in, cv::Scalar& bgr, std::wstring& label) {
    return PinPasteCoordinator::parseHexColor(in, bgr, label);
}

// 通用 CSS/设计色值解析：支持 #RGB/#RRGGBB/#RRGGBBAA、rgb()/rgba()、hsl()/hsla()
bool PinWindow::parseColorString(const std::wstring& in, cv::Scalar& bgr, std::wstring& label) {
    return PinPasteCoordinator::parseColorString(in, bgr, label);
}

// 颜色 → 色卡贴图（委托至 PinPasteCoordinator 单一事实源）
cv::Mat PinWindow::renderColorSwatch(const cv::Scalar& bgr, const std::wstring& label, float dpiScaleOverride) {
    return PinPasteCoordinator::renderColorSwatch(bgr, label, dpiScaleOverride);
}

// 文本/代码 → Mac 极客风卡片贴图（委托至 PinPasteCoordinator 单一事实源）
cv::Mat PinWindow::renderTextToImage(const std::wstring& text) {
    return PinPasteCoordinator::renderTextToImage(text);
}

POINT PinWindow::calculateSmartSpawnPosition(int imageWidth, int imageHeight, const POINT* fallbackCursor, const CaptureRegion* preferredRegion, int padX, int padY) {
    POINT cursor{};
    if (fallbackCursor) {
        cursor = *fallbackCursor;
    } else {
        GetCursorPos(&cursor);
    }

    POINT refPoint = cursor;
    if (preferredRegion && preferredRegion->width > 0 && preferredRegion->height > 0) {
        refPoint = POINT{preferredRegion->x + preferredRegion->width / 2,
                         preferredRegion->y + preferredRegion->height / 2};
    }

    HMONITOR mon = MonitorFromPoint(refPoint, MONITOR_DEFAULTTONEAREST);
    RECT work = tools3000::core::dpi::workArea(mon);

    int minVx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    int minVy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    int maxVw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    int maxVh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
    RECT vScreen{minVx, minVy, minVx + maxVw, minVy + maxVh};

    PinSpawnInput input;
    input.imageWidth = imageWidth;
    input.imageHeight = imageHeight;
    input.padX = padX;
    input.padY = padY;
    input.cursor = cursor;
    input.workArea = work;
    input.virtualScreen = vScreen;

    if (preferredRegion && preferredRegion->width > 0 && preferredRegion->height > 0) {
        input.preferredRegion = PinSpawnRegion{
            preferredRegion->x, preferredRegion->y,
            preferredRegion->width, preferredRegion->height
        };
    }

    auto lastEntry = CaptureHistory::instance().get(0);
    if (lastEntry.has_value() && !lastEntry->image.empty()) {
        PinHistorySnapshot hist;
        hist.imageWidth = lastEntry->image.cols;
        hist.imageHeight = lastEntry->image.rows;
        hist.region = PinSpawnRegion{
            lastEntry->region.x, lastEntry->region.y,
            lastEntry->region.width, lastEntry->region.height
        };
        input.lastHistory = hist;
    }

    for (const auto& pin : s_instances) {
        if (!pin || !pin->isAlive() || !pin->m_hwnd || !IsWindowVisible(pin->m_hwnd)) continue;
        RECT rc{};
        GetWindowRect(pin->m_hwnd, &rc);
        input.existingPins.push_back(rc);
    }

    POINT spawnPos = PinSpawnCalculator::calculate(input);
    LOG_INFO("PinWindow: 智能计算最佳生成坐标 @ ({}, {})", spawnPos.x, spawnPos.y);
    return spawnPos;
}

std::shared_ptr<PinWindow> PinWindow::createFromText(const std::wstring& text) {
    if (text.empty()) return nullptr;
    const size_t firstNonWs = text.find_first_not_of(L" \t\r\n");
    if (firstNonWs == std::wstring::npos) return nullptr;

    POINT pt{};
    GetCursorPos(&pt);
    HMONITOR curMon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    const float monScale = std::clamp(tools3000::core::WinUtils::getUiScaleForMonitor(curMon), 1.0f, 3.5f);

    cv::Mat img;
    float cardCornerRadius = 0.0f;
    std::wstring cardSourceText;
    std::vector<TextCardBlockLayout> cardTextBlocks;

    cv::Scalar colorBgr;
    std::wstring colorLabel;
    if (parseColorString(text, colorBgr, colorLabel)) {
        img = renderColorSwatch(colorBgr, colorLabel, monScale);
        if (!img.empty()) {
            cardCornerRadius = 8.0f * monScale;
            cardSourceText = colorLabel;
        }
    } else {
        img = PinPasteCoordinator::renderTextCard(text, &cardTextBlocks, monScale);
        if (!img.empty()) {
            cardCornerRadius = 8.0f * monScale;
            const size_t firstNonNl = text.find_first_not_of(L"\r\n");
            const size_t lastNonWs = text.find_last_not_of(L" \t\r\n");
            if (firstNonNl != std::wstring::npos && lastNonWs != std::wstring::npos && lastNonWs >= firstNonNl) {
                cardSourceText = text.substr(firstNonNl, lastNonWs - firstNonNl + 1);
            } else {
                cardSourceText = text;
            }
        }
    }
    if (img.empty()) return nullptr;

    PinSpawnInput spawnIn;
    spawnIn.imageWidth = img.cols;
    spawnIn.imageHeight = img.rows;
    spawnIn.cursor = pt;
    spawnIn.workArea = tools3000::core::dpi::workArea(curMon);
    spawnIn.virtualScreen = RECT{
        GetSystemMetrics(SM_XVIRTUALSCREEN),
        GetSystemMetrics(SM_YVIRTUALSCREEN),
        GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN),
        GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN)
    };
    spawnIn.stackVerticallyOnIntersect = true;
    spawnIn.stackGap = tools3000::core::dpi::scaleMetric(8, monScale);
    for (const auto& pin : s_instances) {
        if (!pin || !pin->isAlive() || !pin->m_hwnd || !IsWindowVisible(pin->m_hwnd)) continue;
        RECT rc{};
        GetWindowRect(pin->m_hwnd, &rc);
        spawnIn.existingPins.push_back(rc);
    }
    const POINT spawnPos = PinSpawnCalculator::calculate(spawnIn);

    std::vector<PinOcrBlock> preBlocks;
    preBlocks.reserve(cardTextBlocks.size());
    for (size_t i = 0; i < cardTextBlocks.size(); ++i) {
        PinOcrBlock blk;
        blk.text = cardTextBlocks[i].utf8Text;
        blk.origBox = cardTextBlocks[i].lineBox;
        blk.charBoxes = cardTextBlocks[i].charBoxes;
        blk.layoutRegionId = 0;
        blk.alignedRowId = static_cast<int>(i);
        preBlocks.push_back(std::move(blk));
    }

    LOG_INFO_L("文本贴图：{}x{} @ ({},{})", "Text pin: {}x{} @ ({},{})",
               img.cols, img.rows, spawnPos.x, spawnPos.y);
    return create(img, spawnPos.x, spawnPos.y, cardCornerRadius, std::move(cardSourceText),
                  {}, {}, true, std::move(preBlocks));
}

std::shared_ptr<PinWindow> PinWindow::createFromClipboard() {
    POINT pt;
    GetCursorPos(&pt);

    const ClipboardContentProbe probe = ClipboardUtils::inspectClipboardContent();
    const std::wstring& text = probe.text;
    const bool preferTextOverImage = probe.preferTextOverImage;

    if (preferTextOverImage && !text.empty()) {
        if (auto textPin = createFromText(text)) {
            return textPin;
        }
    }

    // 优先检测剪贴板 CF_HDROP 中的多帧动画 GIF 文件，直接以循环动图贴图呈现
    if (probe.hasImageDropFiles) {
        std::wstring droppedGifPath;
        if (::OpenClipboard(nullptr)) {
            if (HANDLE hDropHandle = ::GetClipboardData(CF_HDROP)) {
                auto hDrop = static_cast<HDROP>(hDropHandle);
                const UINT cnt = ::DragQueryFileW(hDrop, 0xFFFFFFFFu, nullptr, 0);
                for (UINT i = 0; i < cnt && i < 16u; ++i) {
                    const UINT len = ::DragQueryFileW(hDrop, i, nullptr, 0);
                    if (len == 0 || len > 32767u) continue;
                    std::wstring p(len, L'\0');
                    if (::DragQueryFileW(hDrop, i, p.data(), len + 1) > 0 &&
                        PinGifDecoder::hasGifExtension(p)) {
                        droppedGifPath = std::move(p);
                        break;
                    }
                }
            }
            ::CloseClipboard();
        }
        if (!droppedGifPath.empty() && PinGifDecoder::isAnimatedGifFile(droppedGifPath)) {
            if (auto gifPin = createFromGifFile(droppedGifPath)) {
                return gifPin;
            }
        }
    }

    Tools3000PinMetadata meta{};
    meta.magic = 0;
    cv::Mat img = ClipboardUtils::readImageFromClipboard(&meta);

    if (img.empty() && !text.empty()) {
        return createFromText(text);
    }

    if (img.empty()) {
        LOG_INFO("剪贴板贴图：剪贴板无可贴内容");
        return nullptr;
    }

    CaptureRegion reg{};
    const CaptureRegion* pReg = nullptr;
    if (meta.magic == 0x54333030 && meta.regionW > 0 && meta.regionH > 0) {
        reg.x = meta.regionX;
        reg.y = meta.regionY;
        reg.width = meta.regionW;
        reg.height = meta.regionH;
        reg.cornerRadius = meta.cornerRadius;
        pReg = &reg;
    }
    const POINT spawnPos = calculateSmartSpawnPosition(img.cols, img.rows, &pt, pReg, meta.padX, meta.padY);

    LOG_INFO("剪贴板贴图：{}x{} @ ({},{})", img.cols, img.rows, spawnPos.x, spawnPos.y);
    return create(img, spawnPos.x, spawnPos.y, 0.0f, {}, {}, {}, true, {});
}

std::shared_ptr<PinWindow> PinWindow::pasteNextHistoryOrClipboard() {
    // 常规触发默认开启当前虚拟桌面防重复套娃去重；
    // 仅当当前 "Pin Paste" 快捷键本身不含 Shift 时，额外按住 Shift 才解释为显式强制复制新副本，
    // 避免用户将贴图自定义为含 Shift 组合键（如 Ctrl+Shift+V / Shift+F3）时意外永久关闭去重。
    const auto pinHotkey = tools3000::core::HotkeyManager::instance().getHotkeyDef("Pin Paste");
    const bool bindingUsesShift = pinHotkey.has_value() &&
        ((static_cast<UINT>(pinHotkey->modifiers) & static_cast<UINT>(tools3000::core::ModKey::Shift)) != 0);
    const bool forceDuplicate = !bindingUsesShift && ((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0);
    std::unordered_set<uint64_t> activeFps;
    if (!forceDuplicate) {
        for (const auto& inst : s_instances) {
            if (!inst || !inst->m_hwnd || !IsWindow(inst->m_hwnd)) continue;
            if (!tools3000::core::WinUtils::isWindowVisibleOnCurrentDesktop(inst->m_hwnd)) continue;
            if (inst->m_contentFingerprint != 0ULL) {
                activeFps.insert(inst->m_contentFingerprint);
            }
            if (!inst->m_cleanBaseImage.empty()) {
                const uint64_t baseFp = PinPasteCoordinator::computeContentFingerprint(
                    inst->m_cleanBaseImage, inst->m_pinnedSourceText);
                if (baseFp != 0ULL) {
                    activeFps.insert(baseFp);
                }
            }
        }
    }

    auto decision = PinPasteCoordinator::instance().stepNext(
        nullptr,
        forceDuplicate ? nullptr : &activeFps);
    if (!decision.has_value()) return nullptr;
    const auto& d = *decision;

    if (d.alreadyVisibleOnDesktop && !forceDuplicate) {
        std::shared_ptr<PinWindow> existingPin;
        for (auto it = s_instances.rbegin(); it != s_instances.rend(); ++it) {
            const auto& inst = *it;
            if (!inst || !inst->m_hwnd || !IsWindow(inst->m_hwnd)) continue;
            if (!tools3000::core::WinUtils::isWindowVisibleOnCurrentDesktop(inst->m_hwnd)) continue;
            const uint64_t baseFp = inst->m_cleanBaseImage.empty()
                ? 0ULL
                : PinPasteCoordinator::computeContentFingerprint(inst->m_cleanBaseImage, inst->m_pinnedSourceText);
            if (inst->m_contentFingerprint == d.candidate.contentFingerprint ||
                (baseFp != 0ULL && baseFp == d.candidate.contentFingerprint)) {
                existingPin = inst;
                break;
            }
        }
        if (existingPin) {
            if (existingPin->m_folded) {
                existingPin->toggleFold();
            }
            SetWindowPos(existingPin->m_hwnd, existingPin->m_alwaysOnTop ? HWND_TOPMOST : HWND_NOTOPMOST,
                         0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            existingPin->focusWindow();
            existingPin->render();
        }
        const bool isZh = tools3000::core::isUiLanguageChinese();
        std::wstring toastMsg;
        if (d.totalCount <= 1) {
            toastMsg = tools3000::core::trWCstrFor(isZh, L"该贴图已在桌面显示（暂无更多历史截图）", L"Already pinned on desktop (no more history)");
        } else {
            const std::wstring cntStr = std::to_wstring(d.totalCount);
            toastMsg = tools3000::core::trFmtW(L"全部 {0} 张历史贴图均已在桌面显示", L"All {0} history pins are already on desktop", {cntStr});
        }
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{toastMsg});
        return existingPin;
    }

    std::vector<PinOcrBlock> preBlocks;
    preBlocks.reserve(d.candidate.precomputedTextBlocks.size());
    for (size_t i = 0; i < d.candidate.precomputedTextBlocks.size(); ++i) {
        const auto& srcBlk = d.candidate.precomputedTextBlocks[i];
        PinOcrBlock blk;
        blk.text = srcBlk.utf8Text;
        blk.origBox = srcBlk.lineBox;
        blk.charBoxes = srcBlk.charBoxes;
        blk.layoutRegionId = 0;
        blk.alignedRowId = static_cast<int>(i);
        preBlocks.push_back(std::move(blk));
    }

    if (!d.candidate.gifFilePath.empty() && PinGifDecoder::isAnimatedGifFile(d.candidate.gifFilePath)) {
        auto gifPin = createFromGifFile(d.candidate.gifFilePath, d.spawnPos.x, d.spawnPos.y);
        if (gifPin) {
            return gifPin;
        }
    }

    auto pin = create(d.candidate.image, d.spawnPos.x, d.spawnPos.y,
                      d.candidate.cardCornerRadius, d.candidate.sourceText,
                      {}, {}, true, std::move(preBlocks));

    if (d.totalCount > 1 && d.targetIndex > 0) {
        const std::wstring idxStr = std::to_wstring(d.targetIndex + 1);
        const std::wstring totStr = std::to_wstring(d.totalCount);
        std::wstring toastMsg = d.candidate.isFromClipboard
            ? tools3000::core::trFmtW(L"剪贴板贴图 {0}/{1}", L"Clipboard pin {0}/{1}", {idxStr, totStr})
            : tools3000::core::trFmtW(L"历史贴图 {0}/{1}", L"Pin history {0}/{1}", {idxStr, totStr});
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{toastMsg});
    }

    return pin;
}

// ─────────────────────────────────────────────────────────────────────────────
// 战役 3B 扩展：贴图回收栈撤销找回 / GIF 动图循环播放 / 直接取色 / 局部二次裁剪 / OLE 拖出文件
// ─────────────────────────────────────────────────────────────────────────────

void PinWindow::pushSnapshotToRecycleBin() {
    if (s_ocrShuttingDown.load(std::memory_order_acquire)) {
        return;
    }
    if (!m_hwnd || !IsWindow(m_hwnd)) {
        return;
    }

    ClosedPinSnapshot snap;
    if (m_folded && (m_unfoldedRect.right > m_unfoldedRect.left) && (m_unfoldedRect.bottom > m_unfoldedRect.top)) {
        snap.x = m_unfoldedRect.left;
        snap.y = m_unfoldedRect.top;
    } else {
        RECT rc{};
        if (GetWindowRect(m_hwnd, &rc)) {
            snap.x = rc.left;
            snap.y = rc.top;
        }
    }
    snap.scale = m_scale;
    snap.opacity = m_opacity;
    snap.cardCornerRadius = m_cardCornerRadius;
    snap.inverted = m_inverted;
    snap.grayscale = m_grayscale;
    snap.groupId = m_groupId;
    snap.sourceText = m_pinnedSourceText;
    snap.markupElements = m_markupElements;

    {
        std::lock_guard<std::mutex> lock(m_ocrMutex);
        if (m_ocrReady && !m_ocrBlocks.empty()) {
            snap.precomputedTextBlocks = m_ocrBlocks;
        }
    }

    // 若为源自本地原文件的动图 GIF 贴图，直接存储文件路径，零 PNG 编码开销
    if (isAnimatedGif() && !m_gifSourcePath.empty()) {
        std::error_code ec;
        if (std::filesystem::exists(m_gifSourcePath, ec) &&
            std::filesystem::is_regular_file(m_gifSourcePath, ec)) {
            snap.gifFilePath = m_gifSourcePath;
            PinRecycleBin::instance().push(std::move(snap));
            LOG_INFO("PinWindow: pushed GIF pin snapshot to recycle bin (count={})",
                     PinRecycleBin::instance().count());
            return;
        }
    }

    ensureImagesMaterialized();
    cv::Mat canonicalImg;
    if (m_grayscale && !m_colorBackup.empty()) {
        canonicalImg = m_colorBackup.clone();
    } else if (!m_sourceImage.empty()) {
        canonicalImg = m_sourceImage.clone();
    }
    if (canonicalImg.empty()) {
        return;
    }

    // 还原反色状态以便恢复时调用 invertColors() 保持完全可逆
    if (m_inverted) {
        if (canonicalImg.channels() == 4) {
            std::vector<cv::Mat> chs;
            cv::split(canonicalImg, chs);
            chs[0] = 255 - chs[0];
            chs[1] = 255 - chs[1];
            chs[2] = 255 - chs[2];
            cv::merge(chs, canonicalImg);
        } else if (canonicalImg.channels() == 3) {
            canonicalImg = cv::Scalar(255, 255, 255) - canonicalImg;
        }
    }

    try {
        if (!cv::imencode(".png", canonicalImg, snap.compressedImagePng) || snap.compressedImagePng.empty()) {
            return;
        }
        if (!m_cleanBaseImage.empty() &&
            m_cleanBaseImage.data != m_sourceImage.data &&
            !m_markupElements.empty()) {
            cv::imencode(".png", m_cleanBaseImage, snap.compressedCleanBasePng);
        }
    } catch (...) {
        return;
    }

    PinRecycleBin::instance().push(std::move(snap));
    LOG_INFO("PinWindow: pushed closed pin snapshot to recycle bin (count={}, totalBytes={})",
             PinRecycleBin::instance().count(), PinRecycleBin::instance().totalBytes());
}

size_t PinWindow::closedRecycleCount() noexcept {
    return PinRecycleBin::instance().count();
}

std::shared_ptr<PinWindow> PinWindow::undoLastClosed() {
    const bool zh = tools3000::core::isUiLanguageChinese();
    auto snapOpt = PinRecycleBin::instance().popLatest();
    if (!snapOpt.has_value()) {
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(zh, L"暂无可恢复的已关闭贴图", L"No recently closed pins to restore")});
        return nullptr;
    }

    ClosedPinSnapshot snap = std::move(*snapOpt);
    std::shared_ptr<PinWindow> restored;

    // 1. 优先恢复动图 GIF 贴图
    if (!snap.gifFilePath.empty()) {
        std::error_code ec;
        if (std::filesystem::exists(snap.gifFilePath, ec) &&
            std::filesystem::is_regular_file(snap.gifFilePath, ec)) {
            restored = createFromGifFile(snap.gifFilePath, snap.x, snap.y);
            if (restored) {
                const float safeScale = std::clamp(snap.scale, 0.1f, 5.0f);
                const int targetW = (std::max)(16, static_cast<int>(std::lround(restored->m_origWidth * safeScale)));
                const int targetH = (std::max)(16, static_cast<int>(std::lround(restored->m_origHeight * safeScale)));
                const POINT healed = healRestoredPinPosition(snap.x, snap.y, targetW, targetH);
                if (restored->m_hwnd && IsWindow(restored->m_hwnd)) {
                    SetWindowPos(restored->m_hwnd, nullptr, healed.x, healed.y, 0, 0,
                                 SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                }
                if (std::abs(safeScale - 1.0f) > 0.005f) {
                    restored->setScale(safeScale);
                }
            }
        }
    }

    // 2. 静态/文字/标注贴图还原
    if (!restored && !snap.compressedImagePng.empty()) {
        cv::Mat decodedImg;
        cv::Mat decodedCleanBase;
        try {
            decodedImg = cv::imdecode(snap.compressedImagePng, cv::IMREAD_UNCHANGED);
            if (!snap.compressedCleanBasePng.empty()) {
                decodedCleanBase = cv::imdecode(snap.compressedCleanBasePng, cv::IMREAD_UNCHANGED);
            }
        } catch (...) {
            decodedImg.release();
        }
        if (decodedImg.empty()) {
            LOG_WARN("PinWindow: failed to decode recycled pin PNG payload");
            return nullptr;
        }

        const float safeScale = std::clamp(snap.scale, 0.1f, 5.0f);
        const int winW = (std::max)(16, static_cast<int>(std::lround(decodedImg.cols * safeScale)));
        const int winH = (std::max)(16, static_cast<int>(std::lround(decodedImg.rows * safeScale)));
        const POINT healed = healRestoredPinPosition(snap.x, snap.y, winW, winH);
        const bool hadPrecomputedOcr = !snap.precomputedTextBlocks.empty();
        std::vector<PinOcrBlock> preBlocksForNonCard;
        if (hadPrecomputedOcr && snap.sourceText.empty()) {
            preBlocksForNonCard = snap.precomputedTextBlocks;
        }

        restored = create(
            decodedImg,
            healed.x,
            healed.y,
            snap.cardCornerRadius,
            snap.sourceText,
            decodedCleanBase,
            std::move(snap.markupElements),
            /*autoStartLiveOcr=*/!hadPrecomputedOcr,
            snap.sourceText.empty() ? std::vector<PinOcrBlock>{} : std::move(snap.precomputedTextBlocks),
            safeScale);

        if (restored && !preBlocksForNonCard.empty()) {
            std::lock_guard<std::mutex> lock(restored->m_ocrMutex);
            restored->m_ocrBlocks = std::move(preBlocksForNonCard);
            restored->m_ocrReady = true;
        }
    }

    if (!restored) {
        return nullptr;
    }

    if (std::abs(snap.opacity - 1.0f) > 0.005f) {
        restored->setOpacity(snap.opacity);
    }
    if (snap.groupId >= PinGroupConstants::kMinGroupId &&
        snap.groupId <= PinGroupConstants::kMaxGroupId) {
        restored->setGroupId(snap.groupId);
    }
    if (snap.inverted) {
        restored->invertColors();
    }
    if (snap.grayscale) {
        restored->toggleGrayscale();
    }

    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
        tools3000::core::trWCstrFor(zh, L"已恢复最近关闭的贴图", L"Restored last closed pin")});
    LOG_INFO("PinWindow: restored closed pin from recycle bin (remaining={})",
             PinRecycleBin::instance().count());
    return restored;
}

std::shared_ptr<PinWindow> PinWindow::createFromGifFile(const std::wstring& gifPath, int x, int y) {
    auto decodedOpt = PinGifDecoder::decodeGifFile(gifPath);
    if (!decodedOpt.has_value() || !decodedOpt->isValid()) {
        LOG_WARN("PinWindow: failed to decode GIF animation file");
        return nullptr;
    }

    auto anim = std::move(*decodedOpt);
    POINT spawnPos{x, y};
    if (x == INT_MIN || y == INT_MIN) {
        spawnPos = calculateSmartSpawnPosition(anim.canvasWidth, anim.canvasHeight);
    }

    auto pin = create(
        anim.frames[0],
        spawnPos.x,
        spawnPos.y,
        /*cardCornerRadius=*/0.0f,
        /*sourceText=*/{},
        /*cleanBaseImage=*/{},
        /*markupElements=*/{},
        /*autoStartLiveOcr=*/false);
    if (!pin) {
        return nullptr;
    }

    pin->m_gifFrames = std::move(anim.frames);
    pin->m_gifFrameDelaysMs = std::move(anim.delaysMs);
    pin->m_gifFrameIndex = 0;
    pin->m_gifPlaying = (pin->m_gifFrames.size() > 1);
    pin->m_gifSourcePath = gifPath;
    pin->m_contentFingerprint = PinPasteCoordinator::computeContentFingerprint(
        pin->m_sourceImage, L"GIF:" + gifPath);

    if (pin->isAnimatedGif()) {
        pin->scheduleNextGifFrameTimer();
    }
    PinSessionStore::instance().scheduleSave();

    LOG_INFO("PinWindow: created animated GIF pin {}x{} ({} frames)",
             pin->m_origWidth, pin->m_origHeight, pin->m_gifFrames.size());
    return pin;
}

void PinWindow::scheduleNextGifFrameTimer() {
    if (!m_hwnd || !IsWindow(m_hwnd) || !isAnimatedGif() || !m_gifPlaying ||
        m_folded || !IsWindowVisible(m_hwnd)) {
        stopGifAnimTimer();
        return;
    }
    const size_t idx = (m_gifFrameIndex < m_gifFrameDelaysMs.size()) ? m_gifFrameIndex : 0u;
    const UINT delayMs = static_cast<UINT>(std::clamp(m_gifFrameDelaysMs[idx], 20, 10000));
    SetTimer(m_hwnd, kTimerIdGifAnim, delayMs, nullptr);
    m_gifAnimTimerActive = true;
}

void PinWindow::stopGifAnimTimer() noexcept {
    if (m_gifAnimTimerActive && m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kTimerIdGifAnim);
    }
    m_gifAnimTimerActive = false;
}

void PinWindow::applyCurrentGifFrameToDisplay() {
    if (m_gifFrames.empty() || m_gifFrameIndex >= m_gifFrames.size()) {
        return;
    }
    cv::Mat frame = m_gifFrames[m_gifFrameIndex];
    if (frame.empty()) {
        return;
    }

    // 若用户对动图开启了反色或灰度滤镜，实时应用至当前帧
    if (m_inverted || m_grayscale) {
        frame = frame.clone();
        if (m_inverted && frame.channels() == 4) {
            std::vector<cv::Mat> chs;
            cv::split(frame, chs);
            chs[0] = 255 - chs[0];
            chs[1] = 255 - chs[1];
            chs[2] = 255 - chs[2];
            cv::merge(chs, frame);
        }
        if (m_grayscale && frame.channels() == 4) {
            cv::Mat bgr, gray, grayBgra;
            cv::cvtColor(frame, bgr, cv::COLOR_BGRA2BGR);
            cv::cvtColor(bgr, gray, cv::COLOR_BGR2GRAY);
            cv::cvtColor(gray, grayBgra, cv::COLOR_GRAY2BGRA);
            std::vector<cv::Mat> origCh, grayCh;
            cv::split(frame, origCh);
            cv::split(grayBgra, grayCh);
            grayCh[3] = origCh[3];
            cv::merge(grayCh, frame);
        }
    }

    {
        std::lock_guard<std::mutex> lock(m_imageVaultMutex);
        m_sourceImage = frame;
        m_cleanBaseImage = m_sourceImage;
        m_sourceVault.clear();
        m_cleanBaseVault.clear();
        m_vaultSharesCleanWithSource = false;
    }
    ++m_displayImageGeneration;

    // 热路径快速纹理原位更新：尺寸匹配且单张纹理时直接 CopyFromMemory，零 GPU 资源重建
    if (m_bitmap && m_bitmapTiles.empty() &&
        m_uploadedBitmapWidth == frame.cols &&
        m_uploadedBitmapHeight == frame.rows &&
        frame.channels() == 4) {
        cv::Mat premul = frame.clone();
        for (int r = 0; r < premul.rows; ++r) {
            auto* p = reinterpret_cast<cv::Vec4b*>(premul.data + static_cast<size_t>(r) * premul.step[0]);
            for (int c = 0; c < premul.cols; ++c) {
                const uchar a = p[c][3];
                if (a == 0) {
                    p[c][0] = 0; p[c][1] = 0; p[c][2] = 0;
                } else if (a < 255) {
                    p[c][0] = static_cast<uchar>((p[c][0] * a) / 255);
                    p[c][1] = static_cast<uchar>((p[c][1] * a) / 255);
                    p[c][2] = static_cast<uchar>((p[c][2] * a) / 255);
                }
            }
        }
        if (!premul.isContinuous()) {
            premul = premul.clone();
        }
        if (SUCCEEDED(m_bitmap->CopyFromMemory(nullptr, premul.data, static_cast<UINT32>(premul.step[0])))) {
            render();
            return;
        }
    }

    createRenderResources(m_sourceImage);
    render();
}

void PinWindow::advanceGifFrame() {
    if (!isAnimatedGif() || !m_gifPlaying || m_folded ||
        !m_hwnd || !IsWindow(m_hwnd) || !IsWindowVisible(m_hwnd)) {
        stopGifAnimTimer();
        return;
    }
    if (m_zoomStageActive || m_zoomAnimating) {
        // 硬件缩放动画进行中短暂推迟推进帧，避免与缩放舞台争夺渲染，完成后自动衔接
        scheduleNextGifFrameTimer();
        return;
    }

    m_gifFrameIndex = (m_gifFrameIndex + 1u) % m_gifFrames.size();
    applyCurrentGifFrameToDisplay();
    scheduleNextGifFrameTimer();
}

void PinWindow::toggleGifPlayback() {
    if (!isAnimatedGif()) return;
    m_gifPlaying = !m_gifPlaying;
    const bool zh = tools3000::core::isUiLanguageChinese();
    m_gifPauseBadgeText = m_gifPlaying
        ? std::wstring(tools3000::core::trWCstrFor(zh, L"已继续播放", L"Playing"))
        : std::wstring(tools3000::core::trWCstrFor(zh, L"已暂停", L"Paused"));
    m_gifPauseBadgeUntilTick = GetTickCount64() + 800ULL;

    if (m_gifPlaying) {
        scheduleNextGifFrameTimer();
    } else {
        stopGifAnimTimer();
    }
    if (m_hwnd && IsWindow(m_hwnd)) {
        SetTimer(m_hwnd, 2, 830, nullptr);
        render();
    }
    PinSessionStore::instance().scheduleSave();
    LOG_INFO("PinWindow: GIF playback toggled to {}", m_gifPlaying ? "playing" : "paused");
}

bool PinWindow::pickColorAtClientPoint(POINT clientPt, bool complementaryFormat) {
    if (!m_hwnd || !IsWindow(m_hwnd) || m_folded) {
        return false;
    }
    const cv::Mat& img = activeDisplayImage();
    if (img.empty()) {
        return false;
    }

    RECT clientRc{};
    GetClientRect(m_hwnd, &clientRc);
    const int cw = (std::max)(1, static_cast<int>(clientRc.right - clientRc.left));
    const int ch = (std::max)(1, static_cast<int>(clientRc.bottom - clientRc.top));

    const int px = std::clamp(
        static_cast<int>(std::floor(static_cast<double>(clientPt.x) * static_cast<double>(img.cols) / static_cast<double>(cw))),
        0, img.cols - 1);
    const int py = std::clamp(
        static_cast<int>(std::floor(static_cast<double>(clientPt.y) * static_cast<double>(img.rows) / static_cast<double>(ch))),
        0, img.rows - 1);

    int r = 0, g = 0, b = 0;
    if (img.channels() == 4) {
        const cv::Vec4b pxVal = img.at<cv::Vec4b>(py, px);
        b = pxVal[0]; g = pxVal[1]; r = pxVal[2];
    } else if (img.channels() == 3) {
        const cv::Vec3b pxVal = img.at<cv::Vec3b>(py, px);
        b = pxVal[0]; g = pxVal[1]; r = pxVal[2];
    } else if (img.channels() == 1) {
        const uchar gray = img.at<uchar>(py, px);
        r = g = b = gray;
    } else {
        return false;
    }

    const std::wstring colorText = complementaryFormat
        ? std::format(L"rgb({}, {}, {})", r, g, b)
        : std::format(L"#{:02X}{:02X}{:02X}", r, g, b);

    tools3000::core::WinUtils::copyToClipboard(colorText);

    const uint64_t now = GetTickCount64();
    m_colorToastText = colorText;
    m_colorToastSwatch = D2D1::ColorF(r / 255.0f, g / 255.0f, b / 255.0f, 1.0f);
    m_colorToastStartTick = now;
    m_colorToastUntilTick = now + 1600ULL;

    SetTimer(m_hwnd, kTimerIdColorToast, 16, nullptr);
    render();

    LOG_INFO("PinWindow: picked pixel color {} at ({}, {})",
             tools3000::core::WinUtils::wstringToUtf8(colorText), px, py);
    return true;
}

void PinWindow::startCropMode() {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    if (m_cropMode) {
        cancelCropMode();
        return;
    }
    if (m_folded) {
        toggleFold();
    }
    if (m_editingTextReplaceIdx >= 0) {
        commitInPlaceTextReplace(true);
    }
    stopZoomAnimation(true);
    clearTextSelection();
    PinFloatingBarWindow::instance().hideIfOwnedBy(m_hwnd);
    PinNoteCaptionWindow::instance().hideIfOwnedBy(m_hwnd);
    m_cropMode = true;
    m_cropDragging = false;
    m_cropClientRect = RECT{0, 0, 0, 0};
    render();
    LOG_INFO("PinWindow: entered local secondary crop mode");
}

void PinWindow::cancelCropMode() {
    if (!m_cropMode) return;
    if (m_hwnd && GetCapture() == m_hwnd) {
        ReleaseCapture();
    }
    m_cropMode = false;
    m_cropDragging = false;
    m_cropClientRect = RECT{0, 0, 0, 0};
    render();
    LOG_INFO("PinWindow: exited local secondary crop mode");
}

cv::Rect PinWindow::clientCropRectToImageRect() const noexcept {
    if (!m_hwnd || !IsWindow(m_hwnd) || m_origWidth <= 0 || m_origHeight <= 0) {
        return {};
    }
    RECT clientRc{};
    GetClientRect(m_hwnd, &clientRc);
    const int cw = (std::max)(1, static_cast<int>(clientRc.right - clientRc.left));
    const int ch = (std::max)(1, static_cast<int>(clientRc.bottom - clientRc.top));

    const int l = std::clamp(static_cast<int>((std::min)(m_cropClientRect.left, m_cropClientRect.right)), 0, cw);
    const int r = std::clamp(static_cast<int>((std::max)(m_cropClientRect.left, m_cropClientRect.right)), 0, cw);
    const int t = std::clamp(static_cast<int>((std::min)(m_cropClientRect.top, m_cropClientRect.bottom)), 0, ch);
    const int b = std::clamp(static_cast<int>((std::max)(m_cropClientRect.top, m_cropClientRect.bottom)), 0, ch);
    if (r - l < 4 || b - t < 4) {
        return {};
    }

    const int x1 = std::clamp(static_cast<int>(std::floor(static_cast<double>(l) * m_origWidth / cw)), 0, m_origWidth - 1);
    const int y1 = std::clamp(static_cast<int>(std::floor(static_cast<double>(t) * m_origHeight / ch)), 0, m_origHeight - 1);
    const int x2 = std::clamp(static_cast<int>(std::ceil(static_cast<double>(r) * m_origWidth / cw)), x1 + 1, m_origWidth);
    const int y2 = std::clamp(static_cast<int>(std::ceil(static_cast<double>(b) * m_origHeight / ch)), y1 + 1, m_origHeight);
    return cv::Rect(x1, y1, x2 - x1, y2 - y1);
}

bool PinWindow::commitCrop() {
    if (!m_cropMode || !m_hwnd || !IsWindow(m_hwnd)) {
        return false;
    }
    const cv::Rect rawCrop = clientCropRectToImageRect();
    if (rawCrop.width < 4 || rawCrop.height < 4) {
        return false;
    }

    if (GetCapture() == m_hwnd) {
        ReleaseCapture();
    }
    m_cropMode = false;
    m_cropDragging = false;
    m_cropClientRect = RECT{0, 0, 0, 0};

    ensureImagesMaterialized();
    if (m_sourceImage.empty()) {
        render();
        return false;
    }

    const cv::Rect cropRect = rawCrop & cv::Rect(0, 0, m_sourceImage.cols, m_sourceImage.rows);
    if (cropRect.width < 4 || cropRect.height < 4 ||
        (cropRect.width == m_sourceImage.cols && cropRect.height == m_sourceImage.rows)) {
        render();
        return false;
    }

    RECT oldWinRc{};
    GetWindowRect(m_hwnd, &oldWinRc);
    const int oldOrigW = (std::max)(1, m_origWidth);
    const int oldOrigH = (std::max)(1, m_origHeight);

    // 静态贴图保留单步裁前快照支持 Ctrl+Z 一键撤销；动图贴图同步裁切全部帧
    if (!isAnimatedGif()) {
        m_preCropImage = m_sourceImage.clone();
        m_preCropCleanBase = (!m_cleanBaseImage.empty() && m_cleanBaseImage.data != m_sourceImage.data)
            ? m_cleanBaseImage.clone()
            : cv::Mat();
        m_preCropElements = m_markupElements;
        m_preCropWindowRect = oldWinRc;
        m_preCropScale = m_scale;
        m_hasPreCropUndo = true;
    } else {
        for (auto& frame : m_gifFrames) {
            if (!frame.empty()) {
                const cv::Rect fr = cropRect & cv::Rect(0, 0, frame.cols, frame.rows);
                if (fr.width >= 4 && fr.height >= 4) {
                    frame = frame(fr).clone();
                }
            }
        }
        m_gifSourcePath.clear();
        m_hasPreCropUndo = false;
    }

    const bool sharedClean = (!m_cleanBaseImage.empty() && m_cleanBaseImage.data == m_sourceImage.data);
    {
        std::lock_guard<std::mutex> lock(m_imageVaultMutex);
        m_sourceImage = m_sourceImage(cropRect).clone();
        if (sharedClean) {
            m_cleanBaseImage = m_sourceImage;
        } else if (!m_cleanBaseImage.empty()) {
            const cv::Rect cleanSub = cropRect & cv::Rect(0, 0, m_cleanBaseImage.cols, m_cleanBaseImage.rows);
            m_cleanBaseImage = (cleanSub.width >= 4 && cleanSub.height >= 4)
                ? m_cleanBaseImage(cleanSub).clone()
                : m_sourceImage;
        }
        if (!m_colorBackup.empty()) {
            const cv::Rect bakSub = cropRect & cv::Rect(0, 0, m_colorBackup.cols, m_colorBackup.rows);
            if (bakSub.width >= 4 && bakSub.height >= 4) {
                m_colorBackup = m_colorBackup(bakSub).clone();
            } else {
                m_colorBackup.release();
            }
        }
        m_sourceVault.clear();
        m_cleanBaseVault.clear();
        m_vaultSharesCleanWithSource = false;
    }

    // 同步平移所有矢量标注坐标
    const int dx = -cropRect.x;
    const int dy = -cropRect.y;
    for (auto& el : m_markupElements) {
        el.startPt.x += dx;
        el.startPt.y += dy;
        el.endPt.x += dx;
        el.endPt.y += dy;
        for (auto& pt : el.penPoints) {
            pt.x += dx;
            pt.y += dy;
        }
        for (auto& sp : el.textSpans) {
            sp.x += dx;
            sp.y += dy;
        }
        if (el.replaceSourceRect.width > 0 && el.replaceSourceRect.height > 0) {
            el.replaceSourceRect.x += dx;
            el.replaceSourceRect.y += dy;
        }
        for (auto& cb : el.replaceCharBoxes) {
            cb.x += dx;
            cb.y += dy;
        }
        if (el.replaceRightTailRect.width > 0 && el.replaceRightTailRect.height > 0) {
            el.replaceRightTailRect.x += dx;
            el.replaceRightTailRect.y += dy;
        }
        if (el.replaceLastRenderRect.width > 0 && el.replaceLastRenderRect.height > 0) {
            el.replaceLastRenderRect.x += dx;
            el.replaceLastRenderRect.y += dy;
        }
    }

    // 清空失效的 OCR / 翻译 / 文本卡缓存
    m_pinUndoStack.clear();
    m_pinRedoStack.clear();
    m_ocrMarkupPreviewClean = false;
    clearTranslationState();
    m_pinnedSourceText.clear();
    m_cardCornerRadius = 0.0f;
    {
        std::lock_guard<std::mutex> lock(m_ocrMutex);
        m_ocrBlocks.clear();
        m_qrCodes.clear();
        m_selectedBlockIndices.clear();
        m_selectedCharSpans.clear();
        m_hoveredBlockIndex = -1;
        m_ocrReady = false;
    }
    invalidateOcrStateAndRefreshIfSelecting();

    // 精准对齐屏幕几何位置，让裁剪后窗口稳稳留在所选局部区域原处
    const int oldWinW = (std::max)(1, static_cast<int>(oldWinRc.right - oldWinRc.left));
    const int oldWinH = (std::max)(1, static_cast<int>(oldWinRc.bottom - oldWinRc.top));
    const double sx = static_cast<double>(oldWinW) / static_cast<double>(oldOrigW);
    const double sy = static_cast<double>(oldWinH) / static_cast<double>(oldOrigH);
    const int newLeft = oldWinRc.left + static_cast<int>(std::lround(cropRect.x * sx));
    const int newTop = oldWinRc.top + static_cast<int>(std::lround(cropRect.y * sy));

    m_origWidth = m_sourceImage.cols;
    m_origHeight = m_sourceImage.rows;
    const int newW = (std::max)(16, static_cast<int>(std::lround(m_origWidth * m_scale)));
    const int newH = (std::max)(16, static_cast<int>(std::lround(m_origHeight * m_scale)));
    m_contentFingerprint = PinPasteCoordinator::computeContentFingerprint(m_sourceImage, m_pinnedSourceText);

    SetWindowPos(m_hwnd, nullptr, newLeft, newTop, newW, newH, SWP_NOZORDER | SWP_NOACTIVATE);
    updateWindowCornerRegion();
    createRenderResources(m_sourceImage);
    showTransientHudBadge(std::format(L"{} \x00D7 {}", m_origWidth, m_origHeight), 1000, /*triggerInvalidate=*/false);
    render();
    ++m_sessionContentRevision; PinSessionStore::instance().scheduleSave();

    LOG_INFO("PinWindow: committed local crop {}x{} at ({}, {})",
             m_origWidth, m_origHeight, cropRect.x, cropRect.y);
    return true;
}

bool PinWindow::undoLastCrop() {
    if (!m_hasPreCropUndo || m_preCropImage.empty() || !m_hwnd || !IsWindow(m_hwnd)) {
        return false;
    }
    if (m_cropMode) {
        cancelCropMode();
    }
    stopZoomAnimation(false);
    clearTranslationState();

    {
        std::lock_guard<std::mutex> lock(m_imageVaultMutex);
        m_sourceImage = std::move(m_preCropImage);
        m_cleanBaseImage = m_preCropCleanBase.empty() ? m_sourceImage : std::move(m_preCropCleanBase);
        m_sourceVault.clear();
        m_cleanBaseVault.clear();
        m_vaultSharesCleanWithSource = false;
    }
    m_markupElements = std::move(m_preCropElements);
    m_scale = std::clamp(m_preCropScale, 0.1f, 5.0f);
    m_zoomCurScale = m_scale;
    m_zoomTargetScale = m_scale;
    m_origWidth = m_sourceImage.cols;
    m_origHeight = m_sourceImage.rows;
    m_hasPreCropUndo = false;
    m_contentFingerprint = PinPasteCoordinator::computeContentFingerprint(m_sourceImage, m_pinnedSourceText);

    {
        std::lock_guard<std::mutex> lock(m_ocrMutex);
        m_ocrBlocks.clear();
        m_qrCodes.clear();
        m_selectedBlockIndices.clear();
        m_selectedCharSpans.clear();
        m_hoveredBlockIndex = -1;
        m_ocrReady = false;
    }
    invalidateOcrStateAndRefreshIfSelecting();

    const int restoreW = (std::max)(16, static_cast<int>(m_preCropWindowRect.right - m_preCropWindowRect.left));
    const int restoreH = (std::max)(16, static_cast<int>(m_preCropWindowRect.bottom - m_preCropWindowRect.top));
    const POINT healed = healRestoredPinPosition(
        m_preCropWindowRect.left, m_preCropWindowRect.top, restoreW, restoreH);
    SetWindowPos(m_hwnd, nullptr, healed.x, healed.y, restoreW, restoreH, SWP_NOZORDER | SWP_NOACTIVATE);
    updateWindowCornerRegion();
    createRenderResources(m_sourceImage);

    const bool zh = tools3000::core::isUiLanguageChinese();
    showTransientHudBadge(
        tools3000::core::trWCstrFor(zh, L"已撤销裁剪", L"Crop undone"),
        900,
        /*triggerInvalidate=*/false);
    render();
    ++m_sessionContentRevision; PinSessionStore::instance().scheduleSave();

    LOG_INFO("PinWindow: undone last local crop ({}x{})", m_origWidth, m_origHeight);
    return true;
}

bool PinWindow::startDragOutFile() {
    if (!m_hwnd || !IsWindow(m_hwnd)) {
        return false;
    }

    // 防止 DoDragDrop 嵌套消息泵期间贴图窗口被关闭引发 UAF
    std::shared_ptr<PinWindow> keepAlive;
    try {
        keepAlive = shared_from_this();
    } catch (const std::bad_weak_ptr&) {
    }

    ensureImagesMaterialized();
    const cv::Mat& displayImg = activeDisplayImage();
    if (displayImg.empty() && m_gifSourcePath.empty()) {
        return false;
    }

    PinFloatingBarWindow::instance().hideIfOwnedBy(m_hwnd);
    PinNoteCaptionWindow::instance().hideIfOwnedBy(m_hwnd);
    if (GetCapture() == m_hwnd) {
        ReleaseCapture();
    }
    m_isDragging = false;
    m_pendingCtrlDragOut = false;

    std::wstring existingFile;
    cv::Mat exportImg;
    if (isAnimatedGif() && !m_gifSourcePath.empty()) {
        existingFile = m_gifSourcePath;
    } else if (!displayImg.empty()) {
        exportImg = WatermarkRenderer::applyGlobalCaptureWatermarkIfEnabled(displayImg);
    }

    const bool dropped = PinOleDragDrop::startImageFileDrag(exportImg, existingFile, m_noteUtf8);
    LOG_INFO("PinWindow: OLE file drag completed (accepted={})", dropped ? "true" : "false");
    return dropped;
}

// ─────────────────────────────────────────────────────────────────────────────
// 窗口初始化
// ─────────────────────────────────────────────────────────────────────────────

bool PinWindow::initWindow(HINSTANCE hInstance, int x, int y, int w, int h) {
    if (!s_classRegistered) {
        WNDCLASSEXW wc{};
        wc.cbSize = sizeof(wc);
        // 移除老旧单侧右下 CS_DROPSHADOW，由每张贴图独立的 360° 悬浮光学投影 + WDA_EXCLUDEFROMCAPTURE 统一接管
        wc.style = CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS;
        wc.lpfnWndProc = pinWndProc;
        wc.hInstance = hInstance;
        wc.hCursor = LoadCursor(nullptr, IDC_SIZEALL);
        wc.lpszClassName = PIN_CLASS;
        if (!RegisterClassExW(&wc) && GetLastError() == ERROR_CLASS_ALREADY_EXISTS) {
            UnregisterClassW(PIN_CLASS, hInstance);
            RegisterClassExW(&wc);
        }
        s_classRegistered = true;
    }

    m_hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        PIN_CLASS, L"",
        WS_POPUP,
        x, y, w, h,
        nullptr, nullptr, hInstance, this
    );

    if (!m_hwnd) return false;

    SetWindowLongPtrW(m_hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(this));
    SetPropW(m_hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    if (!m_usePerPixelAlpha) {
        SetLayeredWindowAttributes(m_hwnd, 0, 255, LWA_ALPHA);
    }
    m_dpiScale = tools3000::core::WinUtils::getUiScale(m_hwnd);
    applySharpWindowCorners();
    syncImeState(true);
    PinFloatingBarWindow::instance().setCursorRestRescueCallback(&PinWindow::notifyCursorRestOnHwnd);

    return true;
}

}  // namespace tools3000::capture
