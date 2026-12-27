#include "capture/CaptureCoreRegistrar.h"
#include "capture/CaptureEditorRegistrar.h"
#include "capture/CaptureOcrRegistrar.h"
#include "capture/CapturePinRegistrar.h"
#include "capture/CaptureRecorderRegistrar.h"
#include "capture/CaptureRegistrarContext.h"
#include "capture/core/CaptureAudioBridge.h"
#include "capture/core/CaptureFeedbackSound.h"
#include "capture/core/CaptureHistory.h"
#include "capture/core/CaptureWorkflowBridge.h"
#include "capture/core/MarkupEngine.h"
#include "capture/core/MarkupInpaintPipeline.h"
#include "capture/core/MarkupSidecarStore.h"
#include "capture/core/PinEditorBridge.h"
#include "capture/core/ScreenCapture.h"
#include "capture/core/ShortcutHintOverlay.h"
#include "capture/core/TextReplaceEngine.h"
#include "capture/editor/CollageEditorWindow.h"
#include "capture/editor/RegionWorkflowBridge.h"
#include "capture/editor/ScrollCapture.h"
#include "capture/editor/ScrollCaptureOverlay.h"
#include "capture/editor/TransientResultOverlay.h"
#include "capture/pin/PinBorderChromeWindow.h"
#include "capture/pin/PinContextMenu.h"
#include "capture/pin/PinFloatingBarWindow.h"
#include "capture/pin/PinFoldPeekWindow.h"
#include "capture/pin/PinGroupBarOverlay.h"
#include "capture/pin/PinNoteCaptionWindow.h"
#include "capture/pin/PinNotePopup.h"
#include "capture/pin/PinWindow.h"
#include "capture/recorder/RecordingIndicator.h"
#include "capture/recorder/ScreenRecorder.h"
#include "capture/recorder/StudioPreviewWindow.h"
#include "core/Tools3000Version.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/plugin/IPlugin.h"
#include "ocr/DeepOcrEngine.h"
#include "ocr/OcrEngine.h"
#include "ocr/OcrResultWindow.h"

#include <opencv2/core/utility.hpp>
#include <windows.h>

#include <atomic>
#include <chrono>
#include <exception>
#include <future>
#include <memory>
#include <thread>

namespace tools3000::capture {

class CapturePlugin : public tools3000::core::IPlugin {
public:
    const char* getName() const override { return "Capture"; }
    const char* getVersion() const override { return tools3000::version::string(); }

    bool initialize() override {
        LOG_INFO("CapturePlugin: 初始化截图/录屏引擎");
        // 主进程桌面常驻模式收敛为单线程 (cv::setNumThreads(1))，使 OpenCV parallel_for_ 在调用线程内联执行，
        // 从根源彻底阻止 CONCRT140.dll 在主进程初始化不可释放的常驻工作线程池与数十个匿名 Event 句柄。
        // 实证评估：所有重型批处理（OCR 推理、演播室导出、录屏编码）均已隔离于独立短命 Worker 子进程
        // (CaptureWorkerEntry.cpp) 并独立保留多线程并发；主进程仅执行小面积标注滤波与长图窄带模板匹配 (<4ms)。
        {
            const unsigned int hwThreads = std::thread::hardware_concurrency();
            constexpr int cvThreads = 1;
            cv::setNumThreads(cvThreads);
            LOG_INFO("CapturePlugin: configured OpenCV thread limit (role=main_host, hwThreads={}, requested={}, effective={})",
                     hwThreads, cvThreads, cv::getNumThreads());
        }

        PinWindow::resetModuleShutdown();
        PinWindow::setGlobalShowShadow(
            tools3000::core::ConfigManager::instance().get<bool>("/capture/pinShowShadow", true),
            /*persistToConfig=*/false);
        PinWindow::setGlobalShowBorder(
            tools3000::core::ConfigManager::instance().get<bool>("/capture/pinShowBorder", true),
            /*persistToConfig=*/false);
        CaptureHistory::instance().setPersistEnabled(
            tools3000::core::ConfigManager::instance().get<bool>("/capture/persistHistory", true));
        CaptureHistory::instance().loadFromDiskIfNeeded();

        // 截图流程音效（贴图/复制/保存/快速保存）：默认关闭主开关，按需在设置页开启
        tools3000::capture::reloadCaptureFeedbackSoundConfig();

        if (!initializeMarkupTextRenderer()) return false;

        HMODULE hMod = GetModuleHandleW(nullptr);
        ScreenCapture::instance().initialize(hMod);
        ScreenRecorder::instance().initialize();
        RecordingIndicator::instance().initialize(hMod);

        tools3000::ocr::OcrEngine::instance().initialize();
        if (tools3000::core::ConfigManager::instance().get<bool>("/ocr/autoDownloadPackOnStartup", false)) {
            tools3000::core::ConfigManager::instance().set<bool>("/ocr/autoDownloadPackOnStartup", false);
            if (!tools3000::ocr::DeepOcrEngine::instance().isModelInstalled()) {
                LOG_INFO("CapturePlugin: starting background PP-OCRv4 offline pack download requested by installer");
                tools3000::ocr::DeepOcrEngine::instance().startModelDownload();
            }
        }
        // OCR 模型改为首次识字按需懒加载 + 60s 闲置自动卸载，彻底避免开机空跑预占 DirectML 显存与私有提交内存

        const DWORD initThreadId = GetCurrentThreadId();
        m_ctx = {};
        m_ctx.initThreadId = initThreadId;
        m_ctx.ocrPending = std::make_shared<std::atomic<bool>>(false);
        m_ctx.ocrRunning = std::make_shared<std::atomic<bool>>(false);
        m_ctx.ocrTaskGeneration = std::make_shared<std::atomic<uint64_t>>(0);
        m_ctx.ocrWorker = std::make_shared<tools3000::core::ReapableThreadSlot>();
        m_ctx.runOnUiThread = [initThreadId](tools3000::core::MainThreadDispatcher::Task task) {
            if (!task) return;
            auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
            if (dispatcher.isInitialized()) {
                dispatcher.post(std::move(task));
            } else if (GetCurrentThreadId() == initThreadId) {
                task();
            } else {
                LOG_DEBUG("CapturePlugin: skipped off-UI-thread callback while MainThreadDispatcher is uninitialized");
            }
        };
        m_ctx.callOnUiThread = [initThreadId](std::function<nlohmann::json()> task) -> nlohmann::json {
            if (!task) return {{"success", false}, {"error", "empty UI task"}};
            auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
            if (!dispatcher.isInitialized()) {
                if (GetCurrentThreadId() == initThreadId) {
                    return task();
                }
                return {{"success", false}, {"error", "UI dispatcher unavailable"}};
            }
            if (dispatcher.isOwnerThread()) {
                return task();
            }
            auto promise = std::make_shared<std::promise<nlohmann::json>>();
            auto future = promise->get_future();
            if (!dispatcher.post([promise, fn = std::move(task)]() mutable {
                    try {
                        promise->set_value(fn());
                    } catch (const std::exception& e) {
                        promise->set_value(nlohmann::json{{"success", false}, {"error", e.what()}});
                    } catch (...) {
                        promise->set_value(nlohmann::json{{"success", false}, {"error", "UI thread task failed"}});
                    }
                })) {
                return {{"success", false}, {"error", "UI dispatcher unavailable"}};
            }
            if (future.wait_for(std::chrono::seconds(10)) != std::future_status::ready) {
                return {{"success", false}, {"error", "UI thread task timed out"}};
            }
            return future.get();
        };

        registerCaptureCoreModule(m_ctx);
        registerCapturePinModule(m_ctx);
        registerCaptureRecorderModule(m_ctx);
        registerCaptureEditorModule(m_ctx);
        registerCaptureOcrModule(m_ctx);

        // 同步 /capture/autoBypassFullscreen 至热键引擎全屏豁免表，彻底消除假开关
        syncCaptureFullscreenHotkeysExempt();

        auto& mb = tools3000::core::MessageBridge::instance();
        for (const char* asyncMethod : {
                 "recording.getCapabilities", "recording.getEncoderCapabilities", "capture.hasImageSidecar",
                 "ocr.recognizeImageFile", "ocr.importOfflinePack", "ocr.rescanModels",
                 "capture.importAiInpaintModel", "capture.rescanAiInpaintModel", "capture.pinImageFile",
                 "capture.copyHistoryItem", "capture.saveHistoryItemAs", "history.getAll",
                 "translate.testConnection", "translate.multiTranslate", "translate.lookupWord",
                 "translate.exportVocab", "ocr.recognizeVlm", "ocr.testCustomVlm"}) {
            mb.markMethodAsync(asyncMethod);
        }
        return true;
    }

    void shutdown() override {
        LOG_INFO("CapturePlugin: 卸载截图/录屏引擎");
        PinWindow::shutdownSessionPersistence();
        // 先关闭所有外部入口并等待在途回调归零，再停止内部线程和窗口。
        PinWindow::beginModuleShutdown();
        auto& bridge = tools3000::core::MessageBridge::instance();
        bridge.unregisterHandlersByPrefix("capture.");
        bridge.unregisterHandlersByPrefix("recording.");
        bridge.unregisterHandlersByPrefix("ocr.");
        bridge.unregisterHandlersByPrefix("translate.");
        bridge.unregisterHandlersByPrefix("history.");

        auto& hotkeys = tools3000::core::HotkeyManager::instance();
        for (const char* name : {"Screenshot", "Repeat Last Capture", "Delayed Capture", "Quick Fullscreen Capture", "Quick Window Capture",
                                 "Quick Pin Capture", "Quick Copy Capture", "Quick OCR Capture", "Quick Translate Capture",
                                 "Record", "Quick Fullscreen Record", "Record Pause", "Record Snapshot", "OCR", "Pin Toggle",
                                 "Pin Paste", "Pin Undo Close", "Pin Hide All", "Pin Arrange",
                                 "Mute System Audio", "Mute Microphone"}) {
            hotkeys.unregisterHotkey(name);
        }
        auto& bus = tools3000::core::EventBus::instance();
        unregisterGestureSpatialCaptureHandlers(bus, m_ctx.regionOcrSilentCopySubscription);
        for (auto& subId : m_ctx.eventSubscriptions) {
            bus.unsubscribeAndWait(subId);
            subId = 0;
        }
        m_ctx.eventSubscriptions.clear();
        MarkupSidecarStore::shutdownAsyncDeleteWorker();
        PinEditorBridge::clear();
        CaptureWorkflowBridge::clear();
        CaptureAudioBridge::clear();
        ShortcutHintOverlay::instance().setRecordingActiveChecker(nullptr);
        setCaptureRegisteredRecordCallback(nullptr);
        if (m_ctx.configChangeId != 0) {
            tools3000::core::ConfigManager::instance().removeOnChange(m_ctx.configChangeId);
            m_ctx.configChangeId = 0;
        }

        // 阶段 1: 先取消并等待(join)所有后台异步 OCR、长截图、录屏与捕获工作线程彻底合并，
        // 确保不会再有残留后台线程向 MainThreadDispatcher 投递 UI 回调
        if (m_ctx.ocrPending) m_ctx.ocrPending->store(false);
        if (m_ctx.ocrWorker) (void)m_ctx.ocrWorker->joinWhilePumpingSentMessages(3000);
        if (m_ctx.ocrRunning) m_ctx.ocrRunning->store(false);
        ScrollCapture::instance().shutdown();
        ScreenRecorder::instance().waitForAsyncStop();
        ScreenRecorder::instance().shutdown();
        ScreenRecorder::instance().setStateCallback(nullptr);
        ScreenCapture::instance().shutdown();
        ScreenCapture::instance().setCallback(nullptr);
        TransientResultOverlay::shutdownAll();
        PinWindow::closeAll();
        PinWindow::waitForPendingOcrWorkers(5000);

        // 阶段 2: 所有后台任务线程已 100% 停止，最后排空(drain) UI 主线程回调队列并销毁全部 UI 宿主单例
        tools3000::core::MainThreadDispatcher::instance().drain();
        ScrollCaptureOverlay::instance().hide();
        PinFloatingBarWindow::instance().shutdown();
        PinFoldPeekWindow::instance().shutdown();
        PinNotePopup::instance().shutdown();
        PinNoteCaptionWindow::instance().shutdown();
        PinBorderChromeWindow::instance().shutdown();
        PinContextMenu::instance().shutdown();
        PinGroupBarOverlay::instance().shutdown();
        RecordingIndicator::instance().onPause(nullptr);
        RecordingIndicator::instance().onStop(nullptr);
        RecordingIndicator::instance().onSnapshot(nullptr);
        RecordingIndicator::instance().onSendToBack(nullptr);
        RecordingIndicator::instance().onSystemAudioMute(nullptr);
        RecordingIndicator::instance().onMicrophoneMute(nullptr);
        RecordingIndicator::instance().shutdown();
        StudioPreviewWindow::instance().shutdown();
        CollageEditorWindow::instance().shutdown();
        ShortcutHintOverlay::instance().shutdown();
        tools3000::ocr::OcrResultWindow::instance().cleanup();
        tools3000::ocr::OcrEngine::instance().shutdown();
        AiInpaintEngine::instance().releaseResources();
        TextReplaceEngine::clearPatchCache();
        shutdownMarkupTextRenderer();
        m_ctx = {};
    }

private:
    CaptureRegistrarContext m_ctx;
};

} // namespace tools3000::capture

PLUGIN_API tools3000::core::IPlugin* CreatePlugin() {
    static tools3000::capture::CapturePlugin instance;
    return &instance;
}

PLUGIN_API std::uint32_t GetPluginAbiVersion() {
    return tools3000::core::CurrentPluginAbiVersion;
}
