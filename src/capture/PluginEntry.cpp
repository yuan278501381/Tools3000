#include "capture/CaptureFilenameTemplate.h"
#include "capture/CaptureFeedbackSound.h"
#include "core/plugin/IPlugin.h"
#include "core/i18n/UiI18n.h"
#include "core/Tools3000Version.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/ipc/MessageBridge.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "core/utils/ShellIntegrationManager.h"
#include "core/config/ConfigManager.h"
#include "core/config/MicroGuideState.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/HotkeyPolicy.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/translate/TranslationService.h"
#include "core/translate/TranslateDictionaryAndTts.h"
#include "core/translate/VlmVisionOcr.h"
#include "core/utils/ReapableThreadSlot.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/UiThreadJoin.h"
#include "capture/PluginTranslateBridge.h"
#include "capture/ScreenCapture.h"
#include "capture/ClipboardUtils.h"
#include "capture/ScreenRecorder.h"
#include "capture/CaptureRpcHelpers.h"
#include "capture/RecordEncoderPolicy.h"
#include "capture/WgcWindowCaptureBackend.h"
#include "capture/RecordingEnvironmentGuard.h"
#include "capture/RecordingIndicator.h"
#include "capture/StudioBackdropCatalog.h"
#include "capture/StudioPreviewWindow.h"
#include "capture/CollageEditorWindow.h"
#include "capture/WatermarkRenderer.h"
#include "capture/PinWindow.h"
#include "capture/PinContextMenu.h"
#include "capture/PinNotePopup.h"
#include "capture/PinFloatingBarWindow.h"
#include "capture/PinFoldPeekWindow.h"
#include "capture/PinBorderChromeWindow.h"
#include "capture/PinNoteCaptionWindow.h"
#include "capture/PinGroupBarOverlay.h"
#include "capture/PinImageContextMenu.h"
#include "capture/CaptureOverlay.h"
#include "capture/MarkupSidecarStore.h"
#include "capture/CaptureHistory.h"
#include "capture/OcrPresentationCoordinator.h"
#include "capture/RegionWorkflowBridge.h"
#include "capture/CaptureRegionHistory.h"
#include "capture/CaptureBindings.h"
#include "capture/CaptureActionShortcutsConfig.h"
#include "capture/CaptureToolbarConfig.h"
#include "capture/TextReplaceEngine.h"
#include "capture/ShortcutHintOverlay.h"
#include "capture/ScrollCapture.h"
#include "capture/ScrollCaptureOverlay.h"
#include "common/AtomicFile.h"
#include <opencv2/core/utility.hpp>
#include <opencv2/imgcodecs.hpp>
#include "ocr/OcrEngine.h"
#include "ocr/DeepOcrEngine.h"
#include "ocr/OcrWorkerClient.h"
#include "ocr/OcrResultWindow.h"
#include <thread>
#include <filesystem>
#include <atomic>
#include <algorithm>
#include <chrono>
#include <iomanip>
#include <dwmapi.h>
#include <optional>
#include <sstream>
#include <unordered_set>
#include <fstream>
#include <future>
#include <iterator>
#include <shobjidl.h>
#include <windows.h>

namespace tools3000::capture {

namespace {

tools3000::core::HotkeyDef configuredHotkey(const std::string& name,
                                       const tools3000::core::HotkeyDef& fallback) {
    const auto text = tools3000::core::ConfigManager::instance().get<std::string>(
        "/hotkeys/" + name, fallback.toString());
    if (text.empty()) return {};
    return tools3000::core::HotkeyDef::fromString(text).value_or(fallback);
}

std::string timestampedPath(const std::string& directory, const char* prefix,
                            const char* extension) {
    if (directory.empty()) return {};
    const auto now = std::chrono::system_clock::now();
    const auto time = std::chrono::system_clock::to_time_t(now);
    const auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(
        now.time_since_epoch()) % 1000;
    std::tm local{};
    localtime_s(&local, &time);
    std::ostringstream name;
    name << prefix << std::put_time(&local, "%Y%m%d_%H%M%S") << '_'
         << std::setfill('0') << std::setw(3) << ms.count() << extension;
    const auto dir = tools3000::core::WinUtils::utf8ToWstring(directory);
    return tools3000::core::WinUtils::wstringToUtf8((std::filesystem::path(dir) / name.str()).wstring());
}

ImageFormat imageFormatFromConfig(const std::string& value) {
    if (value == "jpg" || value == "jpeg") return ImageFormat::JPEG;
    if (value == "webp") return ImageFormat::WebP;
    if (value == "bmp") return ImageFormat::BMP;
    return ImageFormat::PNG;
}

const char* imageExtension(ImageFormat format) {
    switch (format) {
        case ImageFormat::JPEG: return ".jpg";
        case ImageFormat::WebP: return ".webp";
        case ImageFormat::BMP: return ".bmp";
        default: return ".png";
    }
}

void startRecordingForRegion(const CaptureRegion& region, const RecordSetupOptions& setup);

void syncCaptureFullscreenHotkeysExempt() {
    const bool exempt = !tools3000::core::ConfigManager::instance().get<bool>("/capture/autoBypassFullscreen", true);
    auto& hotkeys = tools3000::core::HotkeyManager::instance();
    for (const auto& name : tools3000::core::HotkeyManager::captureFamilyHotkeyNames()) hotkeys.setHotkeyFullscreenExempt(name, exempt);
}

bool isModifierChordFullscreenAllowedForHotkey(const char* hotkeyName) {
    if (!hotkeyName || !*hotkeyName) return false;
    if (tools3000::core::HotkeyManager::instance().isHotkeyFullscreenExempt(hotkeyName)) return true;
    if (tools3000::core::WinUtils::getFullscreenPolicyMode() != tools3000::core::FullscreenPolicyMode::Smart) return false;
    const auto def = tools3000::core::HotkeyManager::instance().getHotkeyDef(hotkeyName);
    if (!def || def->isEmpty() || def->isDoubleTap() || def->modifiers == tools3000::core::ModKey::None) return false;
    HWND fg = GetForegroundWindow();
    return !(fg && tools3000::core::WinUtils::isWindowGloballyExcluded(fg));
}

CaptureOptions configuredCaptureOptions() {
    auto& config = tools3000::core::ConfigManager::instance();
    CaptureOptions options;
    options.format = imageFormatFromConfig(config.get<std::string>("/capture/format", "png"));
    options.quality = std::clamp(config.get<int>("/capture/quality", 90), 1, 100);
    options.saveToFile = config.get<bool>("/capture/saveToFile", true);
    options.copyToClipboard = config.get<bool>("/capture/copyToClipboard", true);
    options.includeCursor = config.get<bool>("/capture/includeCursor", false);
    options.showCrosshair = config.get<bool>("/capture/showCrosshair", false);
    options.autoDetectWindow = config.get<bool>("/capture/autoDetectWindow", true);
    options.showShortcutHints = config.get<bool>("/capture/showShortcutHints", true);
    options.autoBypassFullscreen = config.get<bool>("/capture/autoBypassFullscreen", true);
    options.filenameTemplate = config.get<std::string>("/capture/filenameTemplate", "Tools3000_{datetime}");
    options.afterSelectionAction = config.get<std::string>("/capture/afterSelectionAction", "toolbar");
    if (options.afterSelectionAction != "toolbar" && options.afterSelectionAction != "copy" && options.afterSelectionAction != "pin" && options.afterSelectionAction != "ocr" && options.afterSelectionAction != "translate") options.afterSelectionAction = "toolbar";
    options.elementDetectGranularity = config.get<std::string>("/capture/elementDetectGranularity", "standard");
    if (options.elementDetectGranularity != "standard" && options.elementDetectGranularity != "fine") options.elementDetectGranularity = "standard";
    options.captureDelaySeconds = std::clamp(config.get<int>("/capture/captureDelaySeconds", 3), 1, 10);
    // 留空 savePath，交由 ScreenCapture::generateSavePath 在冻屏采集到真实来源应用与窗口标题后按 filenameTemplate 动态求值并读取 saveDirectory
    options.savePath.clear();
    CaptureOverlay::instance().setRecordCallback(startRecordingForRegion);
    return options;
}

CaptureOptions configuredCaptureOptionsForHotkey(const char* hotkeyName) {
    auto opts = configuredCaptureOptions();
    if (opts.autoBypassFullscreen && hotkeyName && *hotkeyName &&
        (tools3000::core::HotkeyManager::instance().isHotkeyFullscreenExempt(hotkeyName) ||
         isModifierChordFullscreenAllowedForHotkey(hotkeyName))) {
        opts.autoBypassFullscreen = false;
    }
    return opts;
}

RecordFormat recordFormatFromConfig(const std::string& value) {
    if (value == "mp4_h265") return RecordFormat::MP4_H265;
    if (value == "webm_vp9") return RecordFormat::WebM_VP9;
    if (value == "gif") return RecordFormat::GIF;
    return RecordFormat::MP4_H264;
}

const char* recordExtension(RecordFormat format) {
    switch (format) {
        case RecordFormat::WebM_VP9: return ".webm";
        case RecordFormat::GIF: return ".gif";
        default: return ".mp4";
    }
}

BeautyBackgroundType studioThemeFromConfig(const std::string& raw) {
    if (raw == "sunrise_coral" || raw == "paper_chalk") return BeautyBackgroundType::PaperChalk;
    if (raw == "emerald_sea" || raw == "silk_mist") return BeautyBackgroundType::SilkMist;
    if (raw == "obsidian_dark" || raw == "midnight_graphite") return BeautyBackgroundType::MidnightGraphite;
    if (raw == "minimal_light" || raw == "pure_minimal") return BeautyBackgroundType::PureMinimal;
    if (raw == "airy_glacier") return BeautyBackgroundType::AiryGlacier;
    if (raw == "dusk_mountains") return BeautyBackgroundType::DuskMountains;
    if (raw == "misty_lake_dawn") return BeautyBackgroundType::MistyLakeDawn;
    return BeautyBackgroundType::StudioSlate;
}

void startRecordingForRegion(const CaptureRegion& region, const RecordSetupOptions& setup = {});

bool isAutomatedTestSession() {
    wchar_t buf[16]{};
    const DWORD len = GetEnvironmentVariableW(L"TOOLS3000_TEST_MODE", buf, static_cast<DWORD>(std::size(buf)));
    return len > 0 && std::wstring_view(buf, len) == L"1";
}

void ensureCaptureBeautyDefaultsV2(tools3000::core::ConfigManager& config) {
    if (config.get<int>("/capture/beautyShellDefaultsVersion", 0) >= 2) return;
    const std::string curTheme = config.get<std::string>("/capture/beautyShellTheme", "");
    if (curTheme.empty() || curTheme == "aurora_purple" || curTheme == "studio_slate") config.set<std::string>("/capture/beautyShellTheme", "sunrise_coral");
    config.set<int>("/capture/beautyShellDefaultsVersion", 2);
}

void ensureStudioStageDefaultsV3(tools3000::core::ConfigManager& config) {
    const int schemaVer = config.get<int>("/recording/studioStageSchemaVersion", 0);
    if (schemaVer >= 3) return;
    if (schemaVer < 2) {
        if (config.get<double>("/recording/studioInsetBorder", 0.0) <= 0.01) config.set<double>("/recording/studioInsetBorder", 7.0);
        if (config.get<double>("/recording/studioPaddingRatio", 0.070) <= 0.072) config.set<double>("/recording/studioPaddingRatio", 0.092);
        if (config.get<double>("/recording/studioShadow", 0.65) <= 0.66) config.set<double>("/recording/studioShadow", 0.72);
        if (std::abs(config.get<double>("/recording/studioCornerRadius", 16.0) - 16.0) < 0.01) config.set<double>("/recording/studioCornerRadius", 18.0);
    }
    const std::string curTheme = config.get<std::string>("/recording/studioTheme", "");
    if (curTheme.empty() || curTheme == "aurora_purple" || curTheme == "studio_slate" || curTheme == "blossom_silk") config.set<std::string>("/recording/studioTheme", "mesh_champagne_gold");
    config.set<int>("/recording/studioStageSchemaVersion", 3);
}

RecordOptions configuredRecordOptions(const CaptureRegion& region) {
    auto& config = tools3000::core::ConfigManager::instance();
    ensureStudioStageDefaultsV3(config);
    RecordOptions options;
    options.regionX = region.x;
    options.regionY = region.y;
    options.width = region.width;
    options.height = region.height;
    options.cornerRadius = region.cornerRadius;
    options.fullScreen = false;
    options.format = recordFormatFromConfig(config.get<std::string>("/recording/format", "mp4_h264"));
    options.fps = std::clamp(config.get<int>("/recording/fps", 30), 1, 120);
    options.bitrateMbps = std::clamp(config.get<int>("/recording/bitrate", 8), 1, 100);
    options.includeCursor = config.get<bool>("/recording/includeCursor", true);
    options.showClickEffects = config.get<bool>("/recording/showClickEffects", false);
    options.showClickZoom = config.get<bool>("/recording/showClickZoom", true);
    options.includeKeycast = config.get<bool>("/recording/includeKeycast", true);
    options.captureSystemAudio = config.get<bool>("/recording/captureSystemAudio", kDefaultCaptureSystemAudio);
    options.captureMicrophone = config.get<bool>("/recording/captureMicrophone", kDefaultCaptureMicrophone);
    options.voiceEnhance = config.get<bool>("/recording/voiceEnhance", true);
    options.hideDesktopIcons = config.get<bool>("/recording/hideDesktopIcons", false);
    options.hideTaskbar = config.get<bool>("/recording/hideTaskbar", false);
    options.systemAudioDeviceId = config.get<std::string>("/recording/systemAudioDeviceId", "");
    options.microphoneDeviceId = config.get<std::string>("/recording/microphoneDeviceId", "");
    options.systemAudioVolume = std::clamp(
        config.get<int>("/recording/systemAudioVolume", 100), 0, 200) / 100.0f;
    options.microphoneVolume = std::clamp(
        config.get<int>("/recording/microphoneVolume", 100), 0, 200) / 100.0f;
    options.countdownSeconds = std::clamp(
        config.get<int>("/recording/countdownSeconds", 3), 0, 10);
    options.gifShowProgressBar = config.get<bool>("/recording/gifShowProgressBar", false);
    options.gifLoopCount = std::clamp(config.get<int>("/recording/gifLoopCount", 0), -1, 100);
    options.experimentalGpuEncoding = config.get<bool>(
        "/recording/experimentalGpuEncoding", false);
    options.studioMode = config.get<bool>("/recording/studioMode", true);
    const bool autoZoom = config.get<bool>("/recording/studioAutoZoom", true);
    const int zoomModeInt = std::clamp(config.get<int>("/recording/studioZoomMode", autoZoom ? 1 : 0), 0, 2);
    options.studioConfig.autoZoomEnabled = autoZoom && (zoomModeInt != 0);
    options.studioConfig.zoomMode = (zoomModeInt == 2)
        ? StudioZoomMode::Motion3D
        : (zoomModeInt == 1 ? StudioZoomMode::Zoom2D : StudioZoomMode::None);
    options.studioConfig.typingAutoZoom = config.get<bool>("/recording/typingAutoZoom", false);
    options.studioConfig.defaultZoomFactor = std::clamp(
        static_cast<float>(config.get<double>("/recording/studioZoomFactor", 1.32)), 1.00f, 2.80f);
    options.studioConfig.zoomPacing = std::clamp(
        static_cast<float>(config.get<double>("/recording/studioZoomPacing", 0.32)), 0.0f, 1.0f);
    options.studioConfig.autoZoomSensitivity = std::clamp(
        static_cast<float>(config.get<double>("/recording/studioZoomSensitivity", 0.32)), 0.0f, 1.0f);
    options.studioConfig.focusSpotlightDim = std::clamp(
        static_cast<float>(config.get<double>("/recording/studioFocusSpotlightDim", 0.18)), 0.0f, 0.65f);
    options.studioConfig.lockCameraWhileZoomed =
        config.get<bool>("/recording/studioLockCameraHold", true);
    options.studioConfig.smoothCursorEnabled =
        options.includeCursor && config.get<bool>("/recording/studioSmoothCursor", true);
    options.studioConfig.cursorScale = std::clamp(
        static_cast<float>(config.get<double>("/recording/studioCursorScale", 1.35)), 0.80f, 2.20f);
    options.studioConfig.autoFrameEnabled = config.get<bool>("/recording/studioAutoFrame", true);
    options.studioConfig.paddingRatio = std::clamp(
        static_cast<float>(config.get<double>("/recording/studioPaddingRatio", 0.092)), 0.0f, 0.22f);
    options.studioConfig.cornerRadius = std::clamp(
        static_cast<float>(config.get<double>("/recording/studioCornerRadius", 18.0)), 0.0f, 48.0f);
    options.studioConfig.insetBorderWidth = std::clamp(
        static_cast<float>(config.get<double>("/recording/studioInsetBorder", 7.0)), 0.0f, 16.0f);
    options.studioConfig.insetBorderColorHex =
        config.get<std::string>("/recording/studioInsetBorderColor", "#FFFFFF");
    options.studioConfig.backgroundBlur = std::clamp(
        static_cast<float>(config.get<double>("/recording/studioBgBlur", 0.0)), 0.0f, 40.0f);
    options.studioConfig.shadowIntensity = std::clamp(
        static_cast<float>(config.get<double>("/recording/studioShadow", 0.72)), 0.0f, 1.0f);
    options.studioConfig.motionBlurEnabled = config.get<bool>("/recording/studioMotionBlur", false);
    options.studioConfig.cursorHighlightHalo = config.get<bool>("/recording/studioCursorHalo", false);
    const int clickStyleInt = std::clamp(config.get<int>("/recording/studioClickStyle", 0), 0, 3);
    options.studioConfig.clickEffectStyle = static_cast<StudioClickEffectStyle>(clickStyleInt);
    options.studioConfig.showClickRipple =
        options.showClickEffects && (options.studioConfig.clickEffectStyle != StudioClickEffectStyle::TactileOnly);
    if (options.showClickEffects && options.studioConfig.clickEffectStyle == StudioClickEffectStyle::TactileOnly) {
        options.studioConfig.clickEffectStyle = StudioClickEffectStyle::CrystalPulse;
        options.studioConfig.showClickRipple = true;
    }
    options.studioConfig.customBackgroundPath = config.get<std::string>("/recording/studioCustomBg", "");
    const std::string rawStudioTheme = config.get<std::string>("/recording/studioTheme", "mesh_champagne_gold");
    const auto& resolvedBackdrop = StudioBackdropCatalog::resolvePreset(rawStudioTheme, studioThemeFromConfig(rawStudioTheme));
    options.studioConfig.backgroundPresetKey = resolvedBackdrop.key;
    options.studioConfig.backgroundTheme = resolvedBackdrop.legacyTheme;
    options.studioConfig.autoCaptionsEnabled = config.get<bool>("/recording/studioAutoCaptions", false);
    options.studioConfig.watermark = WatermarkRenderer::loadStudioWatermarkConfig();
    const auto directory = config.get<std::string>(
        "/recording/saveDirectory", config.get<std::string>("/recording/savePath", ""));
    options.outputPath = timestampedPath(directory, "record_", recordExtension(options.format));
    return options;
}

void armRecordPauseHotkey(RecordState state) {
    const bool recording = (state != RecordState::Idle);
    auto& hm = tools3000::core::HotkeyManager::instance();
    for (const char* name : {"Record Pause", "Record Snapshot", "Mute System Audio", "Mute Microphone"}) {
        hm.setHotkeyArmed(
            name,
            tools3000::core::hotkeyShouldBeArmed(
                tools3000::core::hotkeyArmScopeForName(name),
                recording));
    }
}

void configureRecorderStateCallback() {
    ScreenRecorder::instance().setStateCallback([](RecordState state, const RecordStats& stats) {
        tools3000::core::MainThreadDispatcher::instance().post([state, stats]() {
            armRecordPauseHotkey(state);
            auto& indicator = RecordingIndicator::instance();
            if (state == RecordState::Idle) {
                ShortcutHintOverlay::instance().hide();
                tools3000::core::MessageBridge::instance().invokeHandler("keycast.setDockingRegion", {{"active", false}});
                if (ScreenRecorder::instance().isStopping()) {
                    // 后台异步封装落盘正在进行中，保持灵动岛 SAVING 状态直至回调切回完成态
                    return;
                }
                if (!stats.stopReason.empty() &&
                    ScreenRecorder::instance().needsFinalization()) {
                    indicator.showSaving();
                    const std::string stopReason = stats.stopReason;
                    const double fallbackDur = stats.durationSec;
                    ScreenRecorder::instance().stopRecordingAsync(
                        [stopReason, fallbackDur](const std::string& path, const RecordStats& finalStats) {
                            tools3000::core::MainThreadDispatcher::instance().post(
                                [path, stopReason, dur = (finalStats.durationSec > 0.0 ? finalStats.durationSec : fallbackDur)]() {
                                    auto& ind = RecordingIndicator::instance();
                                    const bool isZh = tools3000::core::isUiLanguageChinese();
                                    if (!path.empty()) {
                                        ind.showCompleted(path, dur);
                                        const bool isWeChatLimit = stopReason == "gif_wechat_limit";
                                        const bool diskFailure = stopReason == "low_disk_space" ||
                                            stopReason == "disk_space_query_failed";
                                        std::wstring toastMsg = isWeChatLimit
                                            ? (tools3000::core::trWCstrFor(isZh, L"GIF 已达 20MB 上限并自动保存", L"GIF reached 20 MB limit and saved"))
                                            : (diskFailure
                                                ? (tools3000::core::trWCstrFor(isZh, L"磁盘空间不足，已保存当前录屏", L"Low disk space, recording saved"))
                                                : (tools3000::core::trWCstrFor(isZh, L"录屏已停止并保存", L"Recording stopped and saved")));
                                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{toastMsg});
                                    } else {
                                        ind.hide();
                                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                                            tools3000::core::trWCstrFor(isZh, L"录屏已停止，未生成有效内容", L"Recording stopped, no content saved")});
                                    }
                                });
                        });
                } else if (!indicator.isCompleted() && !indicator.isSaving()) {
                    indicator.hide();
                }
            }
            else {
                indicator.setPaused(state == RecordState::Paused);
                indicator.update(stats.durationSec, stats.frameCount);
                if (state == RecordState::Paused) {
                    ShortcutHintOverlay::instance().show(
                        ShortcutHintContext::RecordingPaused,
                        {LONG_MIN, LONG_MIN},
                        indicator.avoidanceRects());
                } else if (state == RecordState::Countdown) {
                    ShortcutHintOverlay::instance().show(
                        ShortcutHintContext::Recording,
                        {LONG_MIN, LONG_MIN},
                        indicator.avoidanceRects());
                    indicator.update(stats.durationSec, stats.frameCount);
                } else {
                    // 正式录制期间立即收起左下角快捷键提示浮层，严防录进全屏底片
                    ShortcutHintOverlay::instance().hide();
                }
            }
        });
    });
}

static void handleStudioPreviewCompleted(const std::string& savedPath, double savedDur, bool studioExported) {
    const bool zh = tools3000::core::isUiLanguageChinese();
    if (savedPath.empty()) {
        RecordingIndicator::instance().hide();
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(zh, L"已不保存退出，未保留本次录屏", L"Closed without saving recording")});
        return;
    }
    RecordingIndicator::instance().showCompleted(savedPath, savedDur);
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
        studioExported
            ? (tools3000::core::trWCstrFor(zh, L"演播室成片已导出并保存", L"Studio export completed and saved"))
            : (tools3000::core::trWCstrFor(zh, L"录屏已保存", L"Recording saved"))});
}

void stopRecordingWithFeedback() {
    auto& recorder = ScreenRecorder::instance();
    if (recorder.isStopping()) {
        return;
    }
    const double duration = recorder.stats().durationSec;
    const bool willOpenStudio = recorder.wasLastSessionStudioMode() && !isAutomatedTestSession();

    // 第一优先级：微秒级原子冻结桌面与音频采样并等待在途单帧退出，确保后续任何界面切换 0% 混入录屏母带
    recorder.freezeCaptureImmediately();

    auto& indicator = RecordingIndicator::instance();
    ShortcutHintOverlay::instance().hide();
    tools3000::core::MessageBridge::instance().invokeHandler("keycast.setDockingRegion", {{"active", false}});

    // 停止封装期间仅保留轻量级顶部状态胶囊（隐藏全屏等待过渡层，彻底杜绝遮挡屏幕或未就绪窗口闪烁）
    indicator.showSaving();

    recorder.stopRecordingAsync([duration, willOpenStudio](const std::string& path, const RecordStats& finalStats) {
        // 超长录屏无阻塞预处理：在后台收尾工作线程预先备齐预览帧牌组与声学波形，保障 UI 主线程 0ms 无缝切入演播室
        std::vector<cv::Mat> preparedDeck;
        StudioTimelineData preparedTimeline;
        StudioRenderConfig preparedCfg{};
        int preparedBitrate = 10;
        bool openStudioReady = false;

        if (!path.empty()) {
            auto& rec = ScreenRecorder::instance();
            preparedDeck = rec.takeLastStudioPreviewDeck();
            if (willOpenStudio && rec.wasLastSessionStudioMode() && !isAutomatedTestSession()) {
                preparedTimeline = rec.takeLastStudioTimeline();
                preparedCfg = rec.lastStudioConfig();
                preparedBitrate = rec.lastSessionBitrateMbps();
                if (preparedDeck.empty()) {
                    int ow = preparedTimeline.sourceWidth;
                    int oh = preparedTimeline.sourceHeight;
                    double dSec = preparedTimeline.durationMs / 1000.0;
                    StudioVideoCompositor::extractPreviewDeck(
                        path, kStudioProxyMaxLongSide, kStudioProxyMaxFrames, preparedDeck, ow, oh, dSec);
                    if (preparedTimeline.sourceWidth <= 0) preparedTimeline.sourceWidth = ow;
                    if (preparedTimeline.sourceHeight <= 0) preparedTimeline.sourceHeight = oh;
                    if (preparedTimeline.durationMs <= 0 && dSec > 0.0) {
                        preparedTimeline.durationMs = static_cast<int64_t>(std::llround(dSec * 1000.0));
                    }
                }
                if (preparedTimeline.audioWaveformPeaks.empty()) {
                    StudioVideoCompositor::extractAudioWaveformPeaks(path, 4096, preparedTimeline.audioWaveformPeaks);
                }
                openStudioReady = true;
            } else {
                preparedDeck.clear();
                preparedDeck.shrink_to_fit();
                rec.clearStudioTransientData();
            }
        } else {
            ScreenRecorder::instance().clearStudioTransientData();
        }

        tools3000::core::MainThreadDispatcher::instance().post(
            [path,
             dur = (finalStats.durationSec > 0.0 ? finalStats.durationSec : duration),
             openStudioReady,
             deck = std::move(preparedDeck),
             timeline = std::move(preparedTimeline),
             preparedCfg,
             preparedBitrate]() mutable {
                auto& ind = RecordingIndicator::instance();
                const bool isZh = tools3000::core::isUiLanguageChinese();
                if (!path.empty()) {
                    tools3000::core::StatsManager::instance().recordFeatureUsage("use_rec");
                    LOG_INFO("录屏已保存: {}", path);
                    if (openStudioReady) {
                        ind.hide();
                        StudioPreviewWindow::instance().showSession(
                            path,
                            std::move(timeline),
                            preparedCfg,
                            preparedBitrate,
                            handleStudioPreviewCompleted,
                            std::move(deck));
                        return;
                    }
                    StudioPreviewWindow::instance().dismissPreparingOverlay();
                    ind.showCompleted(path, dur);
                    tools3000::core::EventBus::instance().publish(
                        tools3000::core::ShowToastEvent{tools3000::core::trWCstrFor(isZh, L"录屏已保存", L"Recording saved")});
                } else {
                    StudioPreviewWindow::instance().dismissPreparingOverlay();
                    ind.hide();
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                        tools3000::core::trWCstrFor(isZh, L"录屏已停止，未生成有效内容", L"Recording stopped, no content saved")});
                }
            });
    });
}

bool toggleRecordingPauseWithFeedback() {
    auto& recorder = ScreenRecorder::instance();
    const bool isZh = tools3000::core::isUiLanguageChinese();
    if (recorder.state() == RecordState::Recording) {
        recorder.pauseRecording();
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ShowToastEvent{tools3000::core::trWCstrFor(isZh, L"录屏已暂停", L"Recording paused")});
        return true;
    }
    if (recorder.state() == RecordState::Paused) {
        recorder.resumeRecording();
        tools3000::core::EventBus::instance().publish(
            tools3000::core::ShowToastEvent{tools3000::core::trWCstrFor(isZh, L"录屏已继续", L"Recording resumed")});
        return true;
    }
    return false;
}

void toggleSystemAudioMuteWithFeedback() {
    auto& recorder = ScreenRecorder::instance();
    if (!recorder.toggleSystemAudioMuted()) return;
    const auto muted = recorder.stats().systemAudioMuted;
    const bool isZh = tools3000::core::isUiLanguageChinese();
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
        muted
            ? (tools3000::core::trWCstrFor(isZh, L"系统声音已静音", L"System audio muted"))
            : (tools3000::core::trWCstrFor(isZh, L"系统声音已恢复", L"System audio unmuted"))});
}

void toggleMicrophoneMuteWithFeedback() {
    auto& recorder = ScreenRecorder::instance();
    if (!recorder.toggleMicrophoneMuted()) return;
    const auto muted = recorder.stats().microphoneMuted;
    const bool isZh = tools3000::core::isUiLanguageChinese();
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
        muted
            ? (tools3000::core::trWCstrFor(isZh, L"麦克风已静音", L"Microphone muted"))
            : (tools3000::core::trWCstrFor(isZh, L"麦克风已恢复", L"Microphone unmuted"))});
}

void startRecordingForRegion(const CaptureRegion& rawRegion, const RecordSetupOptions& setup) {
    // 若后台已处于倒计时或录制状态，严禁覆盖当前录制的 Keycast 停靠区，立即刷新置顶录制控制条并给出明确操作指引
    if (ScreenRecorder::instance().state() != RecordState::Idle ||
        ScreenRecorder::instance().isStopping()) {
        RecordingIndicator::instance().refreshCaptureAffinity();
        if (HWND indHwnd = FindWindowW(L"Tools3000_RecordingIndicator", nullptr)) {
            SetWindowPos(indHwnd, HWND_TOPMOST, 0, 0, 0, 0,
                         SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE);
        }
        const std::string stopKey = tools3000::core::HotkeyManager::instance().resolveHotkeyDisplayString("Record", "Alt+Shift+R");
        const std::wstring toastMsg = stopKey.empty()
            ? tools3000::core::trW(L"正在录屏中，请点击顶部红色停止按钮结束保存", L"Recording in progress — click the red Stop button to stop and save")
            : tools3000::core::trFmtW(L"正在录屏中，请点击顶部红色停止按钮或按 {0} 结束保存", L"Recording in progress — click the red Stop button or press {0}", {tools3000::core::WinUtils::utf8ToWstring(stopKey)});
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{toastMsg});
        return;
    }

    // 录屏开始前统一将选区宽高对齐偶像素 (>= 2)，消除编码器偶像素裁切导致的与外部呼吸红框/Keycast 停靠区 1px 偏差
    CaptureRegion region = rawRegion;
    if (region.width > 1) region.width &= ~1;
    if (region.height > 1) region.height &= ~1;

    configureRecorderStateCallback();
    auto options = configuredRecordOptions(region);
    options.format = setup.format;
    options.fps = setup.fps;
    if (setup.bitrateMbps > 0) {
        options.bitrateMbps = std::clamp(setup.bitrateMbps, 1, 100);
    }
    options.showClickEffects = setup.showClickEffects;
    options.showClickZoom = setup.showClickZoom;
    options.studioConfig.showClickRipple = setup.showClickEffects;
    if (setup.showClickEffects && options.studioConfig.clickEffectStyle == StudioClickEffectStyle::TactileOnly) {
        options.studioConfig.clickEffectStyle = StudioClickEffectStyle::CrystalPulse;
    }
    options.includeKeycast = setup.includeKeycast;
    options.captureSystemAudio = setup.captureSystemAudio && setup.format != RecordFormat::GIF;
    options.captureMicrophone = setup.captureMicrophone && setup.format != RecordFormat::GIF;
    options.microphoneDeviceId = setup.microphoneDeviceId;
    options.voiceEnhance = setup.voiceEnhance;
    options.countdownSeconds = std::clamp(setup.countdownSeconds, 0, 10);
    options.hideDesktopIcons = setup.hideDesktopIcons;
    options.hideTaskbar = setup.hideTaskbar;
    if (setup.lockTargetWindow && setup.targetWindowHwnd != nullptr && IsWindow(setup.targetWindowHwnd)) {
        options.targetWindowHwnd = setup.targetWindowHwnd;
        options.captureTargetAppAudioOnly = setup.captureTargetAppAudioOnly;
    }
    options.studioMode = setup.studioMode;
    options.studioConfig.typingAutoZoom = setup.studioMode && setup.typingAutoZoom;
    options.studioConfig.autoZoomEnabled = setup.studioMode && (setup.zoomEffectMode != 0);
    options.studioConfig.zoomMode = !setup.studioMode ? StudioZoomMode::None
        : ((setup.zoomEffectMode == 2)
            ? StudioZoomMode::Motion3D
            : (setup.zoomEffectMode == 1 ? StudioZoomMode::Zoom2D : StudioZoomMode::None));
    options.outputPath = timestampedPath(
        tools3000::core::ConfigManager::instance().get<std::string>(
            "/recording/saveDirectory", tools3000::core::ConfigManager::instance().get<std::string>("/recording/savePath", "")),
        "record_", recordExtension(options.format));
    if (options.includeKeycast) {
        tools3000::core::MessageBridge::instance().invokeHandler("keycast.setDockingRegion", {
            {"active", true},
            {"x", region.x},
            {"y", region.y},
            {"width", region.width},
            {"height", region.height}
        });
    }
    if (ScreenRecorder::instance().startRecording(options)) {
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_rec");
        RecordingIndicator::instance().setRecordingRegion(region.x, region.y, region.width, region.height, region.cornerRadius);
        RecordingIndicator::instance().show();
        if (options.countdownSeconds > 0) {
            ShortcutHintOverlay::instance().show(
                ShortcutHintContext::Recording,
                {LONG_MIN, LONG_MIN},
                RecordingIndicator::instance().avoidanceRects());
        } else {
            ShortcutHintOverlay::instance().hide();
        }
    } else {
        tools3000::core::MessageBridge::instance().invokeHandler("keycast.setDockingRegion", {{"active", false}});
        const auto reason = ScreenRecorder::instance().stats().stopReason;
        if (reason != "encoder_initialization_failed") {
            const bool isZh = tools3000::core::isUiLanguageChinese();
            const wchar_t* message = (reason == "output_directory_unavailable" || reason == "output_directory_not_writable")
                ? tools3000::core::trWCstrFor(isZh, L"无法写入录屏保存目录", L"Cannot write to recording output directory")
                : (reason == "insufficient_disk_space"
                    ? tools3000::core::trWCstrFor(isZh, L"剩余空间不足，无法开始录屏", L"Insufficient disk space to start recording")
                    : (reason == "disk_space_query_failed"
                        ? tools3000::core::trWCstrFor(isZh, L"无法检查保存目录的剩余空间", L"Failed to check available disk space")
                        : tools3000::core::trWCstrFor(isZh, L"无法开始录屏，请查看日志", L"Failed to start recording, check logs")));
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{message});
        }
    }
}

void toggleRecording(bool allowSmartModifierBypass = false) {
    auto& recorder = ScreenRecorder::instance();
    if (recorder.isStopping()) {
        return;
    }
    if (recorder.state() == RecordState::Idle) {
        auto opts = configuredCaptureOptions();
        if (allowSmartModifierBypass) {
            opts.autoBypassFullscreen = false;
        }
        if (opts.autoBypassFullscreen) {
            HWND fg = GetForegroundWindow();
            if (fg && tools3000::core::WinUtils::shouldBypassCaptureForWindow(fg)) {
                return;
            }
        } else {
            HWND fg = GetForegroundWindow();
            if (fg && tools3000::core::WinUtils::isWindowGloballyExcluded(fg)) {
                return;
            }
        }
        auto& overlay = CaptureOverlay::instance();
        overlay.setRecordCallback(startRecordingForRegion);
        overlay.startSelection(opts, OverlayMode::RecordRegion);
    } else {
        // Global hotkey and tray action are start/stop. Pause/resume remains an
        // explicit control on the always-visible recording indicator.
        stopRecordingWithFeedback();
    }
}

RecordSetupOptions buildRecordSetupFromConfig() {
    auto& config = tools3000::core::ConfigManager::instance();
    ensureStudioStageDefaultsV3(config);
    RecordSetupOptions setup;
    setup.scopeMode = RecordScopeMode::Fullscreen;
    setup.format = recordFormatFromConfig(config.get<std::string>("/recording/format", "mp4_h264"));
    setup.preferredVideoFormat = recordFormatFromConfig(
        config.get<std::string>("/recording/videoFormat",
                                setup.format == RecordFormat::GIF ? "mp4_h264" : config.get<std::string>("/recording/format", "mp4_h264")));
    setup.fps = std::clamp(config.get<int>("/recording/fps", 30), 1, 120);
    setup.bitrateMbps = std::clamp(config.get<int>("/recording/bitrate", 8), 1, 100);
    setup.qualityLevel = recordBitrateToQualityLevel(setup.bitrateMbps);
    setup.showClickEffects = config.get<bool>("/recording/showClickEffects", false);
    setup.showClickZoom = config.get<bool>("/recording/showClickZoom", true);
    setup.includeKeycast = config.get<bool>("/recording/includeKeycast", true);
    setup.captureSystemAudio = config.get<bool>("/recording/captureSystemAudio", kDefaultCaptureSystemAudio);
    setup.captureMicrophone = config.get<bool>("/recording/captureMicrophone", kDefaultCaptureMicrophone);
    setup.microphoneDeviceId = config.get<std::string>("/recording/microphoneDeviceId", "");
    setup.voiceEnhance = config.get<bool>("/recording/voiceEnhance", true);
    setup.countdownSeconds = std::clamp(config.get<int>("/recording/countdownSeconds", 3), 0, 10);
    setup.hideDesktopIcons = config.get<bool>("/recording/hideDesktopIcons", false);
    setup.hideTaskbar = config.get<bool>("/recording/hideTaskbar", false);
    setup.typingAutoZoom = config.get<bool>("/recording/typingAutoZoom", false);
    setup.studioMode = config.get<bool>("/recording/studioMode", true);
    const bool autoZoom = config.get<bool>("/recording/studioAutoZoom", true);
    setup.zoomEffectMode = autoZoom
        ? std::clamp(config.get<int>("/recording/studioZoomMode", 1), 0, 2)
        : 0;
    setup.lockTargetWindow = false;
    setup.targetWindowHwnd = nullptr;
    return setup;
}

void toggleQuickFullscreenRecording() {
    auto& recorder = ScreenRecorder::instance();
    if (recorder.isStopping()) {
        return;
    }
    if (recorder.state() != RecordState::Idle) {
        stopRecordingWithFeedback();
        return;
    }

    if (CaptureOverlay::instance().isOverlayVisible()) {
        CaptureOverlay::instance().cancel();
    }

    POINT cursor{};
    GetCursorPos(&cursor);
    RECT monRect{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
    if (HMONITOR hmon = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST)) {
        MONITORINFO mi{};
        mi.cbSize = sizeof(mi);
        if (GetMonitorInfoW(hmon, &mi) &&
            mi.rcMonitor.right > mi.rcMonitor.left &&
            mi.rcMonitor.bottom > mi.rcMonitor.top) {
            monRect = mi.rcMonitor;
        }
    }

    CaptureRegion region{};
    region.x = monRect.left;
    region.y = monRect.top;
    region.width = monRect.right - monRect.left;
    region.height = monRect.bottom - monRect.top;
    if (region.width <= 1 || region.height <= 1) {
        return;
    }

    startRecordingForRegion(region, buildRecordSetupFromConfig());
}

bool loadHistoryImageAndMeta(uint64_t id, int index, const std::string& fallbackPath,
                             cv::Mat& outImage, std::string& outFilePath,
                             CaptureRegion& outRegion) {
    if (id > 0) {
        if (const auto entry = CaptureHistory::instance().getById(id)) {
            if (!entry->image.empty()) {
                outImage = entry->image;
                outFilePath = !entry->filePath.empty() ? entry->filePath : fallbackPath;
                outRegion = entry->region;
                return true;
            }
        }
    }
    if (index >= 0) {
        if (const auto entry = CaptureHistory::instance().get(index)) {
            if (!entry->image.empty()) {
                outImage = entry->image;
                outFilePath = !entry->filePath.empty() ? entry->filePath : fallbackPath;
                outRegion = entry->region;
                return true;
            }
        }
    }
    if (!fallbackPath.empty()) {
        try {
            const auto filePath = std::filesystem::path(tools3000::core::WinUtils::utf8ToWstring(fallbackPath));
            std::ifstream stream(filePath, std::ios::binary);
            if (stream) {
                std::vector<unsigned char> bytes(
                    (std::istreambuf_iterator<char>(stream)), std::istreambuf_iterator<char>());
                outImage = cv::imdecode(bytes, cv::IMREAD_UNCHANGED);
                if (!outImage.empty()) {
                    outFilePath = fallbackPath;
                    outRegion.width = outImage.cols;
                    outRegion.height = outImage.rows;
                    return true;
                }
            }
        } catch (...) {
        }
    }
    return false;
}

bool encodeAndWriteImageFile(const cv::Mat& image, const std::filesystem::path& targetPath, int quality) {
    if (image.empty() || targetPath.empty()) return false;
    std::wstring ext = tools3000::core::WinUtils::toLower(targetPath.extension().wstring());
    std::vector<uint8_t> encoded;
    if (ext == L".jpg" || ext == L".jpeg") {
        cv::Mat bgr = image;
        if (image.channels() == 4) cv::cvtColor(image, bgr, cv::COLOR_BGRA2BGR);
        cv::imencode(".jpg", bgr, encoded, {cv::IMWRITE_JPEG_QUALITY, std::clamp(quality, 1, 100)});
    } else if (ext == L".webp") {
        cv::imencode(".webp", image, encoded, {cv::IMWRITE_WEBP_QUALITY, std::clamp(quality, 1, 100)});
    } else if (ext == L".bmp") {
        cv::imencode(".bmp", image, encoded);
    } else {
        cv::imencode(".png", image, encoded, {cv::IMWRITE_PNG_COMPRESSION, 6});
    }
    if (encoded.empty()) return false;
    if (const auto parent = targetPath.parent_path(); !parent.empty()) {
        std::error_code ec;
        std::filesystem::create_directories(parent, ec);
    }
    return tools3000::common::atomicWriteBinaryFileWithFlush(
        targetPath.wstring(), encoded.data(), encoded.size());
}

}  // namespace

static std::atomic<bool> g_ocrPending{false};
static std::atomic<bool> g_ocrRunning{false};
static std::atomic<uint64_t> g_ocrTaskGeneration{0};
static tools3000::core::ReapableThreadSlot g_ocrWorker;

static void releaseOcrTransientMemory() {
    tools3000::core::WinUtils::trimWorkingSet();
}

static std::wstring formatOcrScriptDisplayName(const std::string& scriptId, bool isZh) {
    if (scriptId == "korean") {
        return tools3000::core::trWCstrFor(isZh, L"韩语", L"Korean");
    }
    if (scriptId == "cyrillic") {
        return tools3000::core::trWCstrFor(isZh, L"西里尔文 / 俄语", L"Cyrillic / Russian");
    }
    if (scriptId == "arabic") {
        return tools3000::core::trWCstrFor(isZh, L"阿拉伯语", L"Arabic");
    }
    if (scriptId == "thai") {
        return tools3000::core::trWCstrFor(isZh, L"泰语", L"Thai");
    }
    if (scriptId == "japan") {
        return tools3000::core::trWCstrFor(isZh, L"日语", L"Japanese");
    }
    if (scriptId == "latin") {
        return tools3000::core::trWCstrFor(isZh, L"拉丁欧洲语", L"European Latin");
    }
    return tools3000::core::WinUtils::utf8ToWstring(scriptId);
}

static std::wstring buildOcrResultStatusBadge(const tools3000::ocr::DeepOcrRunStats& stats, bool isZh) {
    // 常规快速识别保持完全静默（返回空串），仅在进入低置信度高精度精修或自动切语种时呈现极轻反馈
    if (stats.serverRefinedCount > 0) {
        return tools3000::core::trFmtW(
            L"高精度精修 {0} 处",
            L"Refined {0} lines",
            {std::to_wstring(stats.serverRefinedCount)});
    }
    if (stats.autoScriptSwitched && !stats.detectedScript.empty() && stats.detectedScript != "cjk") {
        return tools3000::core::trFmtW(
            L"自动切换: {0}",
            L"Auto script: {0}",
            {formatOcrScriptDisplayName(stats.detectedScript, isZh)});
    }
    return {};
}

std::vector<std::wstring> pickOfflineModelPathsViaDialog(
    bool pickFolder,
    const std::wstring& title,
    bool allowMultiSelect) {
    std::vector<std::wstring> results;
    if (pickFolder) {
        tools3000::core::FileDialogRequest req;
        req.mode = tools3000::core::FileDialogMode::PickFolder;
        req.title = title;
        const auto res = tools3000::core::OutOfProcessFileDialog::show(req);
        if (res.accepted && !res.selectedPath.empty()) {
            results.push_back(res.selectedPath);
        }
        return results;
    }

    tools3000::core::FileDialogRequest req{};
    req.mode = tools3000::core::FileDialogMode::OpenFile;
    req.title = title;
    req.allowMultiSelect = allowMultiSelect;
    req.filters = {
        {L"ONNX Models & Offline Packs (*.onnx;*.zip)", L"*.onnx;*.zip"},
        {L"ONNX Model Files (*.onnx)", L"*.onnx"},
        {L"ZIP Archives (*.zip)", L"*.zip"},
        {L"All Files (*.*)", L"*.*"},
    };
    if (allowMultiSelect) {
        const auto picked = tools3000::core::OutOfProcessFileDialog::pickOpenFiles(req);
        results.reserve(picked.size());
        for (const auto& p : picked) {
            if (!p.empty()) {
                results.push_back(p.wstring());
            }
        }
    } else {
        const auto res = tools3000::core::OutOfProcessFileDialog::pickOpenFile(req);
        if (res.accepted && !res.selectedPath.empty()) {
            results.push_back(res.selectedPath.wstring());
        }
    }
    return results;
}

std::vector<std::wstring> extractPathsFromImportParams(const nlohmann::json& params) {
    std::vector<std::wstring> out;
    if (!params.is_object()) return out;
    if (params.contains("paths") && params["paths"].is_array()) {
        for (const auto& el : params["paths"]) {
            if (el.is_string()) {
                const std::string s = el.get<std::string>();
                if (!s.empty()) {
                    out.push_back(tools3000::core::WinUtils::utf8ToWstring(s));
                }
            }
        }
    } else if (params.contains("path") && params["path"].is_string()) {
        const std::string s = params["path"].get<std::string>();
        if (!s.empty()) {
            out.push_back(tools3000::core::WinUtils::utf8ToWstring(s));
        }
    }
    return out;
}

static void startMemoryOcrTask(
    const cv::Mat& capturedImage,
    const CaptureRegion* capturedRegion = nullptr,
    std::optional<OcrCapturePresentation> presentationOverride = std::nullopt) {
    if (capturedImage.empty()) return;
    const bool isZh = tools3000::core::isUiLanguageChinese();
    const uint64_t myGen = g_ocrTaskGeneration.fetch_add(1, std::memory_order_acq_rel) + 1;
    g_ocrRunning.store(true, std::memory_order_release);

    const bool hasAnchor = (capturedRegion != nullptr && capturedRegion->width > 0 && capturedRegion->height > 0);
    const RECT anchorRc = hasAnchor
        ? RECT{capturedRegion->x, capturedRegion->y, capturedRegion->x + capturedRegion->width, capturedRegion->y + capturedRegion->height}
        : RECT{};

    auto& cfg = tools3000::core::ConfigManager::instance();
    const OcrCapturePresentation presentation = presentationOverride.value_or(loadOcrCapturePresentation(cfg));

    if (presentation == OcrCapturePresentation::Ephemeral) {
        g_ocrRunning.store(false, std::memory_order_release);
        cv::Mat imgCopy = capturedImage.clone();
        tools3000::core::MainThreadDispatcher::instance().post([imgCopy = std::move(imgCopy), anchorRc]() {
            TransientResultOverlay::create(
                imgCopy, anchorRc, TransientResultOverlay::Mode::Ocr,
                buildTransientOverlayCallbacks(), /*startAsyncWork=*/true);
        });
        return;
    }

    const bool useWorkbench = (presentation == OcrCapturePresentation::Workbench);
    const bool usePin = (presentation == OcrCapturePresentation::Pin);
    const bool showResultWindow = useWorkbench ||
        (usePin && cfg.get<bool>("/ocr/showResultWindow", true));

    cv::Mat img = capturedImage.clone();
    const uint64_t loadingSessionToken = (useWorkbench || showResultWindow)
        ? tools3000::ocr::OcrResultWindow::instance().beginLoadingSession()
        : 0;
    if (useWorkbench) {
        cv::Mat preview = img.clone();
        tools3000::core::MainThreadDispatcher::instance().post(
            [preview = std::move(preview), hasAnchor, anchorRc, loadingSessionToken]() {
                if (!tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                    return;
                }
                tools3000::ocr::OcrResultWindow::instance().showWorkbenchLoading(
                    preview, hasAnchor ? &anchorRc : nullptr);
            });
    } else if (showResultWindow) {
        tools3000::core::MainThreadDispatcher::instance().post(
            [isZh, hasAnchor, anchorRc, loadingSessionToken]() {
                if (!tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                    return;
                }
                tools3000::ocr::OcrResultWindow::instance().showResult(
                    tools3000::core::trUtf8CstrFor(isZh, "正在识别...", "Recognizing..."),
                    hasAnchor ? &anchorRc : nullptr, {}, {}, tools3000::ocr::OcrTextSource::Loading);
            });
    } else {
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"正在识别...", L"Recognizing...")});
    }

    const DWORD startClipSeq = GetClipboardSequenceNumber();
    g_ocrWorker.startChained([img = std::move(img), myGen, startClipSeq, loadingSessionToken,
                              hasAnchor, anchorRc, presentation, useWorkbench, usePin, showResultWindow]() mutable {
        if (g_ocrTaskGeneration.load(std::memory_order_acquire) != myGen) {
            return;
        }
        const bool zh = tools3000::core::isUiLanguageChinese();
        struct StageCallbackGuard {
            ~StageCallbackGuard() {
                tools3000::ocr::DeepOcrEngine::instance().setStageCallback({});
            }
        } stageGuard;
        tools3000::ocr::DeepOcrEngine::instance().setStageCallback(
            [myGen, zh, showResultWindow](tools3000::ocr::OcrRecognitionStage stage, uint32_t count, const std::string& detail) {
                if (g_ocrTaskGeneration.load(std::memory_order_acquire) != myGen) return;
                std::wstring msgW;
                std::wstring badgeW;
                tools3000::ocr::formatOcrStageFeedback(stage, count, detail, zh, msgW, badgeW);
                if (msgW.empty()) return;
                if (showResultWindow) {
                    const std::string msgUtf8 = tools3000::core::WinUtils::wstringToUtf8(msgW);
                    tools3000::core::MainThreadDispatcher::instance().post([msgUtf8, badgeW]() {
                        tools3000::ocr::OcrResultWindow::instance().updateLoadingStatus(msgUtf8, badgeW);
                    });
                } else {
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msgW});
                }
            });
        try {
            auto page = tools3000::ocr::OcrEngine::instance().extractPage(img);
            if (g_ocrTaskGeneration.load(std::memory_order_acquire) != myGen) {
                return;
            }
            if (page.customVlmAttempted && !page.usedCustomVlm && !page.fallbackReason.empty()) {
                const bool fellBackLocal = (page.activeEngine != "custom_vlm");
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    fellBackLocal
                        ? std::wstring(zh
                            ? L"自定义多模态识图不可用，已自动回退本地 OCR"
                            : L"Custom VLM OCR unavailable; automatically fell back to local OCR")
                        : std::wstring(zh
                            ? L"自定义多模态识图失败，请检查模型地址与密钥配置"
                            : L"Custom VLM OCR failed; please check endpoint URL and API key")
                });
            }
            std::wstring resultBadge;
            std::wstring resultDetail;
            tools3000::ocr::OcrEngine::formatEngineProvenance(
                page.engineSources, page.elapsedMs, zh, resultBadge, resultDetail);
            auto [fullText, source] = tools3000::ocr::collectOcrPageText(
                page.lines, page.qrCodes, /*trailingCrlf=*/true);
            const auto& ocrCfg = tools3000::core::ConfigManager::instance();
            const bool copy = shouldCopyOcrResultToClipboard(
                presentation,
                ocrCfg.get<bool>("/ocr/copyResult", true));
            bool copied = false;
            if (copy) {
                const DWORD nowClipSeq = GetClipboardSequenceNumber();
                if (startClipSeq == 0 || nowClipSeq == startClipSeq) {
                    copied = tools3000::ocr::copyOcrTextToClipboard(fullText, source, &page.lines);
                } else {
                    LOG_INFO("PluginEntry: skipped late OCR clipboard overwrite because clipboard changed (startSeq={}, nowSeq={})",
                             startClipSeq, nowClipSeq);
                }
            }

            if (useWorkbench) {
                tools3000::core::MainThreadDispatcher::instance().post(
                    [img = std::move(img), page = std::move(page), fullText = std::move(fullText), source,
                     hasAnchor, anchorRc, loadingSessionToken, resultBadge = std::move(resultBadge),
                     resultDetail = std::move(resultDetail)]() mutable {
                        if (!tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                            LOG_INFO("PluginEntry: skipped late OCR workbench popup because loading window was dismissed (token={})",
                                     loadingSessionToken);
                            return;
                        }
                        auto payload = buildOcrWorkbenchPayload(
                            img, std::move(page), {std::move(fullText), source},
                            std::move(resultBadge), std::move(resultDetail));
                        tools3000::ocr::OcrResultWindow::instance().showWorkbenchResult(
                            payload, hasAnchor ? &anchorRc : nullptr);
                    });
            } else if (usePin) {
                tools3000::core::MainThreadDispatcher::instance().post(
                    [img = std::move(img), page = std::move(page), fullText = std::move(fullText), source,
                     hasAnchor, anchorRc, loadingSessionToken, resultBadge, resultDetail, showResultWindow, zh]() mutable {
                        RECT currentAnchor = anchorRc;
                        if (!page.lines.empty() || !page.qrCodes.empty()) {
                            CaptureRegion reg{};
                            if (hasAnchor) {
                                reg = {anchorRc.left, anchorRc.top, anchorRc.right - anchorRc.left, anchorRc.bottom - anchorRc.top};
                            }
                            const POINT spawnPos = PinWindow::calculateSmartSpawnPosition(
                                img.cols, img.rows, nullptr, hasAnchor ? &reg : nullptr, 0, 0);
                            auto pin = PinWindow::create(img, spawnPos.x, spawnPos.y, 0.0f, {}, {}, {}, false);
                            if (pin) {
                                pin->injectRecognizedPage(std::move(page.lines), std::move(page.qrCodes),
                                                          std::move(page.engineSources), page.elapsedMs);
                                if (pin->hwnd() && IsWindow(pin->hwnd())) {
                                    GetWindowRect(pin->hwnd(), &currentAnchor);
                                }
                            }
                        }
                        if (showResultWindow &&
                            tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                            tools3000::ocr::OcrResultWindow::instance().showResult(
                                fullText.empty()
                                    ? std::string(tools3000::core::trUtf8CstrFor(zh, "未识别到文字", "No text recognized"))
                                    : fullText,
                                hasAnchor ? &currentAnchor : nullptr, resultBadge, resultDetail, source);
                        }
                    });
            } else {
                std::wstring toastMsg;
                if (fullText.empty()) {
                    toastMsg = tools3000::core::trWCstrFor(zh, L"未识别到文字", L"No text recognized");
                } else {
                    toastMsg = copied
                        ? std::wstring(tools3000::core::trWCstrFor(zh, L"文字已复制到剪贴板", L"Text copied to clipboard"))
                        : std::wstring(tools3000::core::trWCstrFor(zh, L"文字识别完成", L"Text recognition completed"));
                    if (!resultBadge.empty()) toastMsg += L" (" + resultBadge + L")";
                }
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{toastMsg});
                releaseOcrTransientMemory();
            }
        } catch (const std::exception& e) {
            LOG_ERROR("OCR 后台线程异常: {}", e.what());
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::trWCstrFor(zh, L"OCR 识别失败", L"OCR recognition failed")});
        } catch (...) {
            LOG_ERROR("OCR 后台线程未知异常");
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::trWCstrFor(zh, L"OCR 识别失败", L"OCR recognition failed")});
        }
        if (g_ocrTaskGeneration.load(std::memory_order_acquire) == myGen) {
            g_ocrRunning.store(false, std::memory_order_release);
        }
    });
}

static void onCaptureCompletedForOcr(const tools3000::capture::CaptureResult& result) {
    if (result.success) {
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_cap");
    }
    if (!g_ocrPending.exchange(false)) return;
    if (!result.success || result.filePath.empty()) return;

    const bool isZh = tools3000::core::isUiLanguageChinese();
    std::string path = result.filePath;
    if (g_ocrRunning.exchange(true)) {
        std::error_code ec;
        std::filesystem::remove(path, ec);
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"OCR 正在识别，请稍候", L"OCR recognition in progress, please wait")});
        return;
    }
    if (!tools3000::core::ConfigManager::instance().get<bool>("/ocr/showResultWindow", true)) {
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"正在识别...", L"Recognizing...")});
    }
    const DWORD startClipSeq = GetClipboardSequenceNumber();
    g_ocrWorker.start([path, startClipSeq]() {
        const bool zh = tools3000::core::isUiLanguageChinese();
        struct FileStageGuard {
            ~FileStageGuard() {
                tools3000::ocr::DeepOcrEngine::instance().setStageCallback({});
            }
        } stageGuard;
        tools3000::ocr::DeepOcrEngine::instance().setStageCallback(
            [zh](tools3000::ocr::OcrRecognitionStage stage, uint32_t count, const std::string& detail) {
                std::wstring msgW;
                std::wstring badgeW;
                tools3000::ocr::formatOcrStageFeedback(stage, count, detail, zh, msgW, badgeW);
                if (msgW.empty()) return;
                const bool showWin = tools3000::core::ConfigManager::instance().get<bool>("/ocr/showResultWindow", true);
                if (showWin) {
                    const std::string msgUtf8 = tools3000::core::WinUtils::wstringToUtf8(msgW);
                    tools3000::core::MainThreadDispatcher::instance().post([msgUtf8, badgeW]() {
                        tools3000::ocr::OcrResultWindow::instance().updateLoadingStatus(msgUtf8, badgeW);
                    });
                } else {
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{msgW});
                }
            });
        try {
            const auto page = tools3000::ocr::OcrEngine::instance().recognizeImageFilePage(path);
            std::string text;
            const tools3000::ocr::OcrResult* prevLine = nullptr;
            for (const auto& r : page.lines) {
                if (r.text.empty()) continue;
                if (!text.empty() && prevLine != nullptr) {
                    if (!tools3000::ocr::OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
                            text, r.text, &prevLine->box, &r.box)) {
                        text += '\n';
                    }
                }
                text += r.text;
                prevLine = &r;
            }
            std::wstring resultBadge;
            std::wstring resultDetail;
            tools3000::ocr::OcrEngine::formatEngineProvenance(
                page.engineSources, page.elapsedMs, zh, resultBadge, resultDetail);
            if (text.empty()) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::trWCstrFor(zh, L"未识别到文字", L"No text recognized")});
            } else {
                const auto& ocrCfg = tools3000::core::ConfigManager::instance();
                const bool copy = shouldCopyOcrResultToClipboard(
                    loadOcrCapturePresentation(ocrCfg), ocrCfg.get<bool>("/ocr/copyResult", true));
                const bool showResult = ocrCfg.get<bool>("/ocr/showResultWindow", true);
                bool copied = false;
                if (copy) {
                    const DWORD nowClipSeq = GetClipboardSequenceNumber();
                    if (startClipSeq == 0 || nowClipSeq == startClipSeq) {
                        copied = tools3000::ocr::copyOcrTextToClipboard(
                            text, tools3000::ocr::OcrTextSource::Body, &page.lines);
                    } else {
                        LOG_INFO("PluginEntry: skipped late file OCR clipboard overwrite because clipboard changed (startSeq={}, nowSeq={})",
                                 startClipSeq, nowClipSeq);
                    }
                }
                if (showResult) {
                    tools3000::core::MainThreadDispatcher::instance().post(
                        [text = std::move(text), resultBadge, resultDetail]() {
                            tools3000::ocr::OcrResultWindow::instance().showResult(
                                text, nullptr, resultBadge, resultDetail);
                        });
                } else {
                    std::wstring toastMsg = copied
                        ? std::wstring(tools3000::core::trWCstrFor(zh, L"文字已复制到剪贴板", L"Text copied to clipboard"))
                        : std::wstring(tools3000::core::trWCstrFor(zh, L"文字识别完成", L"Text recognition completed"));
                    if (!resultBadge.empty()) {
                        toastMsg += L" (" + resultBadge + L")";
                    }
                    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{toastMsg});
                }
            }
        } catch (const std::exception& e) {
            LOG_ERROR("OCR 后台线程异常: {}", e.what());
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::trWCstrFor(zh, L"OCR 识别失败", L"OCR recognition failed")});
        } catch (...) {
            LOG_ERROR("OCR 后台线程未知异常");
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                tools3000::core::trWCstrFor(zh, L"OCR 识别失败", L"OCR recognition failed")});
        }
        std::error_code ec;
        std::filesystem::remove(path, ec);
        g_ocrRunning.store(false);
    });
}


static void triggerOcrCapture(std::optional<OcrCapturePresentation> presentationOverride = std::nullopt,
                              bool allowSmartModifierBypass = false) {
    auto opts = configuredCaptureOptions();
    if (allowSmartModifierBypass) {
        opts.autoBypassFullscreen = false;
    }
    if (opts.autoBypassFullscreen) {
        HWND fg = GetForegroundWindow();
        if (fg && tools3000::core::WinUtils::shouldBypassCaptureForWindow(fg)) {
            return;
        }
    } else {
        HWND fg = GetForegroundWindow();
        if (fg && tools3000::core::WinUtils::isWindowGloballyExcluded(fg)) {
            return;
        }
    }
    auto& ocr = tools3000::ocr::OcrEngine::instance();
    if (!ocr.isAvailable()) {
        const bool isZh = tools3000::core::isUiLanguageChinese();
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"未找到 OCR 语言包", L"No OCR language pack installed")});
        return;
    }
    LOG_INFO("OCR Capture Triggered");
    // 用户显式呼出 OCR 框选：趁拖框的 500~1500ms 异步预热独立 OCR Worker 管道握手（纯截图零触发）
    tools3000::ocr::OcrWorkerClient::instance().prewarmAsync();
    // 专项直达框选 SSOT：松手即识别交付（按住 Alt 停工具栏微调），零剪贴板/文件/历史污染
    applyDirectRegionActionCaptureDefaults(opts);
    opts.onImageCaptured = [presentationOverride](const cv::Mat& image, const CaptureRegion& reg) {
        startMemoryOcrTask(image, &reg, presentationOverride);
    };
    g_ocrPending.store(false);
    tools3000::capture::ScreenCapture::instance().startCapture(opts);
}

static void triggerTranslateCapture() {
    auto opts = configuredCaptureOptions();
    if (opts.autoBypassFullscreen) {
        HWND fg = GetForegroundWindow();
        if (fg && tools3000::core::WinUtils::shouldBypassCaptureForWindow(fg)) {
            return;
        }
    }
    auto& ocr = tools3000::ocr::OcrEngine::instance();
    if (!ocr.isAvailable()) {
        const bool isZh = tools3000::core::isUiLanguageChinese();
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(isZh, L"未找到 OCR 语言包", L"No OCR language pack installed")});
        return;
    }
    LOG_INFO("Capture Translate Triggered");
    // 用户显式呼出截图翻译框选：趁拖框异步预热独立 OCR Worker 管道握手（纯截图零触发）
    tools3000::ocr::OcrWorkerClient::instance().prewarmAsync();
    applyDirectRegionActionCaptureDefaults(opts);
    opts.onImageCaptured = [](const cv::Mat& image, const CaptureRegion& reg) {
        if (image.empty()) return;
        tools3000::core::StatsManager::instance().recordFeatureUsage("use_tr");
        const RECT anchorRc{reg.x, reg.y, reg.x + reg.width, reg.y + reg.height};
        cv::Mat imgCopy = image.clone();
        tools3000::core::MainThreadDispatcher::instance().post([imgCopy = std::move(imgCopy), anchorRc]() {
            TransientResultOverlay::create(
                imgCopy, anchorRc, TransientResultOverlay::Mode::Translate,
                buildTransientOverlayCallbacks(), /*startAsyncWork=*/true);
        });
    };
    tools3000::capture::ScreenCapture::instance().startCapture(opts);
}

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
        ScreenCapture::instance().setCallback(onCaptureCompletedForOcr);
        ScreenRecorder::instance().initialize();
        CaptureOverlay::instance().setRecordCallback(startRecordingForRegion);

        auto& indicator = RecordingIndicator::instance();
        indicator.initialize(hMod);
        indicator.onPause([]() {
            toggleRecordingPauseWithFeedback();
        });
        indicator.onStop([]() {
            stopRecordingWithFeedback();
        });
        indicator.onSnapshot([]() {
            ScreenRecorder::instance().requestSnapshot();
        });
        indicator.onSendToBack([]() {
            HWND target = ScreenRecorder::instance().activeTargetWindow();
            if (!target || !IsWindow(target)) return;
            const bool nowBg = RecordingEnvironmentGuard::instance().toggleBackgroundWindow(target);
            const bool isZh = tools3000::core::isUiLanguageChinese();
            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                nowBg
                    ? tools3000::core::trWCstrFor(isZh, L"目标窗口已静默置底，后台持续纯净录制中", L"Target window sent to background (still recording at full FPS)")
                    : tools3000::core::trWCstrFor(isZh, L"目标窗口已恢复至前台", L"Target window restored to foreground")});
        });
        indicator.onSystemAudioMute(toggleSystemAudioMuteWithFeedback);
        indicator.onMicrophoneMute(toggleMicrophoneMuteWithFeedback);

        tools3000::ocr::OcrEngine::instance().initialize();
        if (tools3000::core::ConfigManager::instance().get<bool>("/ocr/autoDownloadPackOnStartup", false)) {
            tools3000::core::ConfigManager::instance().set<bool>("/ocr/autoDownloadPackOnStartup", false);
            if (!tools3000::ocr::DeepOcrEngine::instance().isModelInstalled()) {
                LOG_INFO("CapturePlugin: starting background PP-OCRv4 offline pack download requested by installer");
                tools3000::ocr::DeepOcrEngine::instance().startModelDownload();
            }
        }
        // OCR 模型改为首次识字按需懒加载 + 60s 闲置自动卸载，彻底避免开机空跑预占 DirectML 显存与私有提交内存

        
        auto& mb = tools3000::core::MessageBridge::instance();
        auto& bus = tools3000::core::EventBus::instance();

        const DWORD initThreadId = GetCurrentThreadId();
        auto runOnUiThread = [initThreadId](tools3000::core::MainThreadDispatcher::Task task) {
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

        auto callOnUiThread = [initThreadId](std::function<nlohmann::json()> task) -> nlohmann::json {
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

        // 订阅 EventBus 上的托盘/快捷键/手势空间动作触发事件
        m_screenshotSubscription = bus.subscribe<tools3000::core::ActionTriggerScreenshotEvent>([runOnUiThread](const tools3000::core::ActionTriggerScreenshotEvent& ev) {
            runOnUiThread([ev]() { g_ocrPending.store(false); auto opts = configuredCaptureOptions(); (void)applyGestureSpatialBoundsToCaptureOptions(opts, ev); tools3000::capture::ScreenCapture::instance().startCapture(opts); });
        });
        m_regionOcrSilentCopySubscription = registerGestureSpatialCaptureHandlers(bus, runOnUiThread, [](std::optional<RECT> bounds, double dpi) {
            dispatchSilentGestureBoundsOcrCopy(bounds, dpi, configuredCaptureOptions().autoBypassFullscreen, g_ocrTaskGeneration, g_ocrRunning, g_ocrWorker, []() { triggerOcrCapture(OcrCapturePresentation::SilentCopy); }, []() { releaseOcrTransientMemory(); });
        });
        m_recordingSubscription = bus.subscribe<tools3000::core::ActionToggleRecordingEvent>([runOnUiThread](const tools3000::core::ActionToggleRecordingEvent&) { runOnUiThread([]() { toggleRecording(); }); });
        m_ocrSubscription = bus.subscribe<tools3000::core::ActionTriggerOcrEvent>([runOnUiThread](const tools3000::core::ActionTriggerOcrEvent&) { runOnUiThread([]() { triggerOcrCapture(); }); });
        m_translateCaptureSubscription = bus.subscribe<tools3000::core::ActionTriggerCaptureTranslateEvent>([runOnUiThread](const tools3000::core::ActionTriggerCaptureTranslateEvent&) { runOnUiThread([]() { triggerTranslateCapture(); }); });

        auto refreshCaptureAndOcrThemesOnUi = []() {
            tools3000::capture::CaptureOverlay::instance().reloadThemeColors();
            tools3000::capture::PinWindow::refreshAllVisualsAndGroupBar();
            tools3000::capture::RecordingIndicator::instance().reloadTheme();
            tools3000::capture::StudioPreviewWindow::instance().reloadTheme();
            tools3000::capture::ScrollCaptureOverlay::instance().reloadTheme();
            tools3000::capture::ShortcutHintOverlay::instance().reloadTheme();
            tools3000::ocr::OcrResultWindow::instance().reloadTheme();
        };

        m_themeSubscription = bus.subscribe<tools3000::core::ThemeChangedEvent>([runOnUiThread, refreshCaptureAndOcrThemesOnUi](const tools3000::core::ThemeChangedEvent&) {
            runOnUiThread(refreshCaptureAndOcrThemesOnUi);
        });
        PinGroupPalette::ensureLoadedFromConfig();
        m_configChangeId = tools3000::core::ConfigManager::instance().onChange([runOnUiThread, refreshCaptureAndOcrThemesOnUi](const std::string& key) {
            if (key == "*" || key.starts_with("/capture/pinGroups") ||
                key == "/capture/pinShowBorder" ||
                key == "/capture/pinShowShadow" ||
                key == "/capture/pinBorderStyle" ||
                key == "/capture/pinGroupBarMode" ||
                key == "/capture/pinToolbarShowAnnotate" ||
                key == "/capture/pinToolbarShowOcr" ||
                key == "/capture/pinToolbarShowTranslate" ||
                key == "/capture/pinToolbarTriggerMode" ||
                key == "/capture/pinInteractionMode") {
                const bool syncShadow = (key == "*" || key == "/capture/pinShowShadow");
                const bool syncBorder = (key == "*" || key == "/capture/pinShowBorder");
                const bool syncBorderStyle = (key == "*" || key == "/capture/pinBorderStyle");
                const bool reloadGroups = (key == "*" || key.starts_with("/capture/pinGroups"));
                runOnUiThread([reloadGroups, syncShadow, syncBorder, syncBorderStyle]() {
                    if (reloadGroups) PinGroupPalette::reloadFromConfig();
                    PinWindow::syncGlobalVisualsFromConfig(syncShadow, syncBorder, syncBorderStyle);
                });
            }
            if (key == "*" || key == "/capture/persistHistory") {
                const bool persistHist = tools3000::core::ConfigManager::instance().get<bool>("/capture/persistHistory", true);
                CaptureHistory::instance().setPersistEnabled(persistHist);
                CaptureHistory::instance().loadFromDiskIfNeeded();
            }
            if (key == "*" || key == "/capture" || key == "/capture/autoBypassFullscreen") {
                runOnUiThread([]() {
                    syncCaptureFullscreenHotkeysExempt();
                });
            }
            if (key == "*" || key == "/general/theme" || key == "/general/accentColor") {
                runOnUiThread(refreshCaptureAndOcrThemesOnUi);
            }
        });
        
        mb.registerHandler("capture.triggerScreenshot", [runOnUiThread](const nlohmann::json&) -> nlohmann::json {
            runOnUiThread([]() {
                g_ocrPending.store(false);
                tools3000::capture::ScreenCapture::instance().startCapture(configuredCaptureOptions());
            });
            return {{"success", true}};
        });

        mb.registerHandler("capture.triggerDelayed", [runOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            auto opts = configuredCaptureOptions();
            int delaySeconds = opts.captureDelaySeconds;
            if (params.is_object() && params.contains("delaySeconds") && params["delaySeconds"].is_number_integer()) {
                delaySeconds = std::clamp(params["delaySeconds"].get<int>(), 0, 10);
            }
            runOnUiThread([opts, delaySeconds]() {
                g_ocrPending.store(false);
                if (delaySeconds <= 0) {
                    tools3000::capture::ScreenCapture::instance().startCapture(opts);
                } else {
                    tools3000::capture::ScreenCapture::instance().startDelayedCapture(opts, delaySeconds);
                }
            });
            return {{"success", true}, {"delaySeconds", delaySeconds}};
        });

        mb.registerHandler("capture.undoClosePin", [callOnUiThread](const nlohmann::json&) -> nlohmann::json {
            return callOnUiThread([]() -> nlohmann::json {
                const auto restored = tools3000::capture::PinWindow::undoLastClosed();
                return {
                    {"success", true},
                    {"restored", static_cast<bool>(restored)},
                    {"remaining", static_cast<uint64_t>(tools3000::capture::PinWindow::closedRecycleCount())}
                };
            });
        });

        mb.registerHandler("capture.pinGifFile", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object() || !params.contains("path") || !params["path"].is_string()) {
                return {{"success", false}, {"error", "path is required"}};
            }
            const std::string pathUtf8 = params["path"].get<std::string>();
            if (pathUtf8.empty()) {
                return {{"success", false}, {"error", "path is empty"}};
            }
            const std::wstring pathW = tools3000::core::WinUtils::utf8ToWstring(pathUtf8);
            return callOnUiThread([pathW]() -> nlohmann::json {
                const auto pin = tools3000::capture::PinWindow::createFromGifFile(pathW);
                return {{"success", static_cast<bool>(pin)}};
            });
        });

        mb.registerHandler("capture.triggerFullscreen", [callOnUiThread](const nlohmann::json&) -> nlohmann::json {
            return callOnUiThread([]() -> nlohmann::json {
                g_ocrPending.store(false);
                const auto res = tools3000::capture::ScreenCapture::instance().captureFullScreen(configuredCaptureOptions());
                return {
                    {"success", res.success},
                    {"filePath", res.filePath},
                    {"width", res.imageWidth},
                    {"height", res.imageHeight},
                    {"error", res.errorMessage}
                };
            });
        });

        mb.registerHandler("capture.triggerActiveWindow", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            HWND targetHwnd = nullptr;
            if (params.is_object() && params.contains("hwnd") && params["hwnd"].is_number_integer()) {
                targetHwnd = reinterpret_cast<HWND>(static_cast<uintptr_t>(params["hwnd"].get<int64_t>()));
            }
            if (!targetHwnd || !IsWindow(targetHwnd)) {
                targetHwnd = GetForegroundWindow();
            }
            return callOnUiThread([targetHwnd]() -> nlohmann::json {
                g_ocrPending.store(false);
                const auto res = tools3000::capture::ScreenCapture::instance().captureWindow(
                    targetHwnd, configuredCaptureOptions());
                return {
                    {"success", res.success},
                    {"filePath", res.filePath},
                    {"width", res.imageWidth},
                    {"height", res.imageHeight},
                    {"error", res.errorMessage}
                };
            });
        });

        mb.registerHandler("capture.triggerOcr", [runOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            std::optional<OcrCapturePresentation> overridePres;
            if (params.is_object() && params.contains("presentation") && params["presentation"].is_string()) {
                const std::string raw = params["presentation"].get<std::string>();
                if (isValidOcrPresentationString(raw)) {
                    overridePres = parseOcrCapturePresentation(raw);
                }
            }
            runOnUiThread([overridePres]() {
                triggerOcrCapture(overridePres);
            });
            return {{"success", true}};
        });
        registerRegionWorkflowHandlers(mb);

        mb.registerHandler("capture.toggleRecording", [runOnUiThread](const nlohmann::json&) -> nlohmann::json {
            runOnUiThread([]() {
                toggleRecording();
            });
            return {{"success", true}};
        });

        mb.registerHandler("capture.toggleQuickFullscreenRecording", [runOnUiThread](const nlohmann::json&) -> nlohmann::json {
            runOnUiThread([]() {
                toggleQuickFullscreenRecording();
            });
            return {{"success", true}};
        });

        auto serializeRegionHistoryItems = []() -> nlohmann::json {
            nlohmann::json arr = nlohmann::json::array();
            for (const auto& entry : CaptureRegionHistory::instance().entries()) {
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
            return arr;
        };

        auto buildRegionHistoryStatePayload = [serializeRegionHistoryItems]() -> nlohmann::json {
            const auto& rh = CaptureRegionHistory::instance();
            return {
                {"items", serializeRegionHistoryItems()},
                {"maxEntries", rh.maxEntries()},
                {"pinnedCount", rh.pinnedCount()},
                {"primaryWidth", GetSystemMetrics(SM_CXSCREEN)},
                {"primaryHeight", GetSystemMetrics(SM_CYSCREEN)}
            };
        };

        auto persistAndBroadcastRegionHistory = [serializeRegionHistoryItems, buildRegionHistoryStatePayload]() -> bool {
            const auto arr = serializeRegionHistoryItems();
            const bool saved = tools3000::core::ConfigManager::instance().set<nlohmann::json>(
                "/capture/regionHistoryItems", arr);
            tools3000::core::MessageBridge::instance().pushEvent(
                "capture:regionHistoryChanged",
                buildRegionHistoryStatePayload());
            return saved;
        };

        // 加载历史截图选区记忆上限与跨重启持久化快照（兼容旧数组格式与完整对象格式）
        {
            auto& cfg = tools3000::core::ConfigManager::instance();
            const int limit = std::clamp(
                cfg.get<int>("/capture/regionHistoryLimit",
                             static_cast<int>(CaptureRegionHistory::kDefaultMaxEntries)),
                static_cast<int>(CaptureRegionHistory::kMinConfigurableEntries),
                static_cast<int>(CaptureRegionHistory::kMaxConfigurableEntries));
            auto& regionHistory = CaptureRegionHistory::instance();
            regionHistory.setMaxEntries(static_cast<std::size_t>(limit));
            const auto savedItems = cfg.get<nlohmann::json>("/capture/regionHistoryItems", nlohmann::json::array());
            if (savedItems.is_array() && !savedItems.empty()) {
                std::vector<CaptureRegionEntry> restored;
                restored.reserve(savedItems.size());
                for (const auto& entry : savedItems) {
                    if (entry.is_object() &&
                        entry.contains("l") && entry.contains("t") &&
                        entry.contains("r") && entry.contains("b") &&
                        entry["l"].is_number_integer() && entry["t"].is_number_integer() &&
                        entry["r"].is_number_integer() && entry["b"].is_number_integer()) {
                        CaptureRegionEntry item{};
                        item.id = entry.value("id", std::string{});
                        item.rect = RECT{
                            entry["l"].get<LONG>(),
                            entry["t"].get<LONG>(),
                            entry["r"].get<LONG>(),
                            entry["b"].get<LONG>()
                        };
                        item.name = entry.value("name", std::string{});
                        item.pinned = entry.value("pinned", false);
                        item.updatedAt = entry.value("updatedAt", static_cast<int64_t>(0));
                        restored.push_back(std::move(item));
                    } else if (entry.is_array() && entry.size() == 4 &&
                               entry[0].is_number_integer() && entry[1].is_number_integer() &&
                               entry[2].is_number_integer() && entry[3].is_number_integer()) {
                        CaptureRegionEntry item{};
                        item.rect = RECT{
                            entry[0].get<LONG>(),
                            entry[1].get<LONG>(),
                            entry[2].get<LONG>(),
                            entry[3].get<LONG>()
                        };
                        restored.push_back(std::move(item));
                    }
                }
                regionHistory.loadEntries(restored);
            }
        }

        auto& hotkeys = tools3000::core::HotkeyManager::instance();
        hotkeys.registerHotkey("Screenshot", configuredHotkey("Screenshot", {tools3000::core::ModKey::None, VK_F1}), []() {
            g_ocrPending.store(false);
            tools3000::capture::ScreenCapture::instance().startCapture(configuredCaptureOptionsForHotkey("Screenshot"));
        });
        hotkeys.registerHotkey("Repeat Last Capture", configuredHotkey("Repeat Last Capture", {tools3000::core::ModKey::Shift, VK_F1}), []() {
            g_ocrPending.store(false);
            auto opts = configuredCaptureOptionsForHotkey("Repeat Last Capture");
            opts.autoApplyLastRegion = true;
            tools3000::capture::ScreenCapture::instance().startCapture(opts);
        });
        hotkeys.registerHotkey("Delayed Capture", configuredHotkey("Delayed Capture", {}), []() {
            g_ocrPending.store(false);
            const auto opts = configuredCaptureOptionsForHotkey("Delayed Capture");
            tools3000::core::MainThreadDispatcher::instance().post([opts]() {
                tools3000::capture::ScreenCapture::instance().startDelayedCapture(opts, opts.captureDelaySeconds);
            });
        });
        hotkeys.registerHotkey("Quick Fullscreen Capture", configuredHotkey("Quick Fullscreen Capture", {}), []() {
            g_ocrPending.store(false);
            const auto opts = configuredCaptureOptionsForHotkey("Quick Fullscreen Capture");
            tools3000::core::MainThreadDispatcher::instance().post([opts]() {
                (void)tools3000::capture::ScreenCapture::instance().captureFullScreen(opts);
            });
        });
        hotkeys.registerHotkey("Quick Window Capture", configuredHotkey("Quick Window Capture", {}), []() {
            g_ocrPending.store(false);
            const HWND fg = GetForegroundWindow();
            const auto opts = configuredCaptureOptionsForHotkey("Quick Window Capture");
            tools3000::core::MainThreadDispatcher::instance().post([fg, opts]() {
                (void)tools3000::capture::ScreenCapture::instance().captureWindow(fg, opts);
            });
        });
        for (const auto& [hkName, relAct] : std::initializer_list<std::pair<const char*, const char*>>{
                 {"Quick Pin Capture", "pin"}, {"Quick Copy Capture", "copy"},
                 {"Quick OCR Capture", "ocr"}, {"Quick Translate Capture", "translate"}}) {
            hotkeys.registerHotkey(hkName, configuredHotkey(hkName, {}), [hkName, relAct]() {
                g_ocrPending.store(false);
                auto opts = configuredCaptureOptionsForHotkey(hkName);
                opts.afterSelectionAction = relAct; opts.suppressFirstRunGuide = true;
                tools3000::capture::ScreenCapture::instance().startCapture(opts);
            });
        }
        hotkeys.registerHotkey("Record", configuredHotkey("Record", {tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, 'R'}), []() {
            toggleRecording(isModifierChordFullscreenAllowedForHotkey("Record"));
        });
        hotkeys.registerHotkey("Quick Fullscreen Record", configuredHotkey("Quick Fullscreen Record", {}), []() {
            toggleQuickFullscreenRecording();
        });
        hotkeys.registerHotkey("Record Pause", configuredHotkey("Record Pause", {tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Shift, 'P'}), []() {
            toggleRecordingPauseWithFeedback();
        });
        hotkeys.setHotkeyScope("Record Pause", "recording");
        hotkeys.registerHotkey("Record Snapshot", configuredHotkey("Record Snapshot", {tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Shift, 'S'}), []() {
            ScreenRecorder::instance().requestSnapshot();
        });
        hotkeys.setHotkeyScope("Record Snapshot", "recording");
        hotkeys.registerHotkey("OCR", configuredHotkey("OCR", {tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, 'O'}), []() {
            triggerOcrCapture(std::nullopt, isModifierChordFullscreenAllowedForHotkey("OCR"));
        });
        hotkeys.registerHotkey("Pin Toggle", configuredHotkey("Pin Toggle", {tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, 'X'}), []() {
            tools3000::capture::PinWindow::toggleClickThroughUnderCursor();
        });
        hotkeys.registerHotkey("Pin Paste", configuredHotkey("Pin Paste", {tools3000::core::ModKey::None, VK_F3}), []() {
            if (tools3000::core::HotkeyManager::instance().tryInvokeContextualPinPaste()) {
                return;
            }
            tools3000::capture::PinWindow::pasteNextHistoryOrClipboard();
        });
        hotkeys.registerHotkey("Pin Undo Close", configuredHotkey("Pin Undo Close", {tools3000::core::ModKey::Shift, VK_F3}), []() {
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                (void)tools3000::capture::PinWindow::undoLastClosed();
            });
        });
        hotkeys.registerHotkey("Pin Hide All", configuredHotkey("Pin Hide All", {tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, 'H'}), []() {
            tools3000::capture::PinWindow::toggleHideAll();
        });
        hotkeys.registerHotkey("Pin Arrange", configuredHotkey("Pin Arrange", {tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, 'G'}), []() {
            tools3000::capture::PinWindow::arrangeAll();
        });
        hotkeys.registerHotkey("Mute System Audio", configuredHotkey("Mute System Audio", {tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, 'S'}), []() {
            toggleSystemAudioMuteWithFeedback();
        });
        hotkeys.setHotkeyScope("Mute System Audio", "recording");
        hotkeys.registerHotkey("Mute Microphone", configuredHotkey("Mute Microphone", {tools3000::core::ModKey::Ctrl | tools3000::core::ModKey::Alt | tools3000::core::ModKey::Shift, 'M'}), []() {
            toggleMicrophoneMuteWithFeedback();
        });
        hotkeys.setHotkeyScope("Mute Microphone", "recording");
        // 注册完全部录屏域热键后统一按当前录制状态卸下/武装，彻底消除平时常驻全局占用
        armRecordPauseHotkey(ScreenRecorder::instance().state());
        configureRecorderStateCallback();
        // 同步 /capture/autoBypassFullscreen 至热键引擎全屏豁免表，彻底消除假开关
        syncCaptureFullscreenHotkeysExempt();

        mb.registerHandler("capture.getSettings", [](const nlohmann::json&) -> nlohmann::json {
            auto& config = tools3000::core::ConfigManager::instance();
            ensureCaptureBeautyDefaultsV2(config);
            const auto wmCfg = tools3000::capture::WatermarkRenderer::loadGlobalCaptureConfig();
            const auto actionShortcuts = tools3000::capture::loadCaptureActionShortcutsFromConfig();
            return {
                {"format", config.get<std::string>("/capture/format", "png")},
                {"quality", config.get<int>("/capture/quality", 90)},
                {"saveToFile", config.get<bool>("/capture/saveToFile", true)},
                {"copyToClipboard", config.get<bool>("/capture/copyToClipboard", true)},
                {"copyAsDropFile", config.get<bool>(tools3000::capture::kCaptureCopyAsDropFileConfigKey, false)},
                {"includeCursor", config.get<bool>("/capture/includeCursor", false)},
                {"saveDirectory", config.get<std::string>(
                    "/capture/saveDirectory", config.get<std::string>("/capture/savePath", ""))},
                {"filenameTemplate", config.get<std::string>("/capture/filenameTemplate", "Tools3000_{datetime}")},
                {"saveAsFilenameTemplate", tools3000::capture::loadConfiguredSaveAsFilenameTemplate(config)},
                {"afterSelectionAction", config.get<std::string>("/capture/afterSelectionAction", "toolbar")},
                {"doubleClickCopyWhileMarking", config.get<bool>("/capture/doubleClickCopyWhileMarking", true)},
                {"elementDetectGranularity", config.get<std::string>("/capture/elementDetectGranularity", "standard")},
                {"selectionBorderColor", config.get<std::string>("/capture/selectionBorderColor", "#FFFFFF")},
                {"overlayRenderer", tools3000::capture::multi_monitor_policy::overlayRendererPreferenceToString(
                    tools3000::capture::multi_monitor_policy::parseOverlayRendererPreference(
                        config.get<std::string>("/capture/overlayRenderer", "auto")))},
                {"copyColorAutoExit", config.get<bool>("/capture/copyColorAutoExit", true)},
                {"scrollAutoStart", config.get<bool>("/capture/scrollAutoStart", false)},
                {"captureDelaySeconds", std::clamp(config.get<int>("/capture/captureDelaySeconds", 3), 1, 10)},
                {"showCrosshair", config.get<bool>("/capture/showCrosshair", false)},
                {"autoDetectWindow", config.get<bool>("/capture/autoDetectWindow", true)},
                {"showShortcutHints", config.get<bool>("/capture/showShortcutHints", true)},
                // 截图流程音效（贴图/复制/保存/快速保存），主开关默认关闭，子场景默认启用以便开启主开关即刻生效
                {"feedbackSoundEnabled", config.get<bool>(tools3000::capture::capture_feedback_sound_keys::kEnabled, false)},
                {"feedbackSoundPaste", config.get<bool>(tools3000::capture::capture_feedback_sound_keys::kPaste, true)},
                {"feedbackSoundCopy", config.get<bool>(tools3000::capture::capture_feedback_sound_keys::kCopy, true)},
                {"feedbackSoundSave", config.get<bool>(tools3000::capture::capture_feedback_sound_keys::kSave, true)},
                {"feedbackSoundQuickSave", config.get<bool>(tools3000::capture::capture_feedback_sound_keys::kQuickSave, true)},
                {"autoBypassFullscreen", config.get<bool>("/capture/autoBypassFullscreen", true)},
                {"beautyShellEnabled", config.get<bool>("/capture/beautyShellEnabled", false)},
                {"beautyShellStyle", config.get<std::string>("/capture/beautyShellStyle", "canvas")},
                {"beautyShellMacTheme", config.get<std::string>("/capture/beautyShellMacTheme", "auto")},
                {"beautyShellTheme", config.get<std::string>("/capture/beautyShellTheme", "sunrise_coral")},
                {"beautyShellPadding", config.get<int>("/capture/beautyShellPadding", kBeautyPaddingAuto)},
                {"beautyShellRadius", config.get<int>("/capture/beautyShellRadius", 12)},
                {"beautyShellTornEdges", static_cast<int>(normalizeBeautyTornEdgesMask(
                    static_cast<uint8_t>(config.get<int>("/capture/beautyShellTornEdges", static_cast<int>(kBeautyTornBottom)) & 0xFF)))},
                {"beautyShellMinimalShadow", config.get<bool>("/capture/beautyShellMinimalShadow", true)},
                {"beautyShellMinimalBorder", config.get<bool>("/capture/beautyShellMinimalBorder", true)},
                {"watermarkEnabled", wmCfg.enabled},
                {"watermarkMode", static_cast<int>(wmCfg.mode)},
                {"watermarkImagePath", wmCfg.imagePathUtf8},
                {"watermarkText", wmCfg.textTemplate},
                {"watermarkAnchor", static_cast<int>(wmCfg.anchor)},
                {"watermarkScale", static_cast<double>(wmCfg.scale)},
                {"watermarkOpacity", static_cast<double>(wmCfg.opacity)},
                {"watermarkPolicyForced", wmCfg.policyForced},
                {"sizeUnit", config.get<std::string>("/capture/sizeUnit", "px")},
                {"showSizePosition", config.get<bool>("/capture/showSizePosition", true)},
                {"showSizeUnit", config.get<bool>("/capture/showSizeUnit", true)},
                {"regionHistoryLimit", std::clamp(
                    config.get<int>("/capture/regionHistoryLimit",
                                    static_cast<int>(CaptureRegionHistory::kDefaultMaxEntries)),
                    static_cast<int>(CaptureRegionHistory::kMinConfigurableEntries),
                    static_cast<int>(CaptureRegionHistory::kMaxConfigurableEntries))},
                {"regionHistoryKey", CaptureRegionHistory::normalizeCycleKeyName(
                    config.get<std::string>("/capture/regionHistoryKey", "R"))},
                {"regionHistoryCount", static_cast<int>(CaptureRegionHistory::instance().size())},
                {"shortcutPin", actionShortcuts.pin.canonical},
                {"shortcutOcr", actionShortcuts.ocr.canonical},
                {"shortcutTranslate", actionShortcuts.translate.canonical},
                {"shortcutQrCode", actionShortcuts.qrCode.canonical},
                {"shortcutScrollCapture", actionShortcuts.scrollCapture.canonical},
                {"pinDoubleClickAction", PinWindow::doubleClickActionToString(PinWindow::parseDoubleClickAction(config.get<std::string>("/capture/pinDoubleClickAction", "edit")))},
                {"pinFoldThumbnailMode", PinWindow::foldThumbnailModeToString(PinWindow::parseFoldThumbnailMode(config.get<std::string>("/capture/pinFoldThumbnailMode", "smart")))},
                {"pinFoldHoverPeek", config.get<bool>("/capture/pinFoldHoverPeek", true)},
                {"pinZoomAnchorMode", PinWindow::zoomAnchorModeToString(PinWindow::configuredZoomAnchorMode())},
                {"pinMiddleClickAction", PinWindow::middleClickActionToString(
                    config.get<bool>("/capture/pinMiddleClickClose", false)
                        ? PinWindow::MiddleClickAction::Close
                        : PinWindow::parseMiddleClickAction(
                              config.get<std::string>("/capture/pinMiddleClickAction", "reset_scale")))},
                {"pinMiddleClickClose",
                    config.get<bool>("/capture/pinMiddleClickClose", false) ||
                    PinWindow::parseMiddleClickAction(
                        config.get<std::string>("/capture/pinMiddleClickAction", "reset_scale")) == PinWindow::MiddleClickAction::Close},
                {"pinInteractionMode",
                    config.get<std::string>("/capture/pinInteractionMode", "text_first") == "drag_first"
                        ? "drag_first"
                        : "text_first"},
                {"pinToolbarShowAnnotate", config.get<bool>("/capture/pinToolbarShowAnnotate", true)},
                {"pinToolbarShowOcr", config.get<bool>("/capture/pinToolbarShowOcr", true)},
                {"pinToolbarShowTranslate", config.get<bool>("/capture/pinToolbarShowTranslate", true)},
                {"pinToolbarTriggerMode", pinToolbarTriggerModeToString(PinWindow::configuredToolbarTriggerMode())},
                {"pinShowBorder", config.get<bool>("/capture/pinShowBorder", true)},
                {"pinShowShadow", config.get<bool>("/capture/pinShowShadow", true)},
                {"pinAutoFitOversized", config.get<bool>("/capture/pinAutoFitOversized", true)},
                {"restorePinsOnStartup", config.get<bool>("/capture/restorePinsOnStartup", true)},
                {"persistHistory", config.get<bool>("/capture/persistHistory", true)},
                {"keepEditableLayers", config.get<bool>("/capture/keepEditableLayers", true)},
                {"reannotateClipboardPolicy", tools3000::capture::MarkupSidecarStore::normalizeReannotateClipboardPolicy(
                    config.get<std::string>("/capture/reannotateClipboardPolicy", "append"))},
                {"pinBorderStyle", pinBorderStyleToString(parsePinBorderStyle(
                    config.get<std::string>("/capture/pinBorderStyle", "soft_glow")))},
                {"pinGroupBarMode", PinGroupBarOverlay::displayModeToString(
                    PinGroupBarOverlay::loadConfiguredDisplayMode())},
                {"contextMenuPinImage", PinImageContextMenu::isExplorerContextMenuRegistered()},
                {"toolbarOrder", tools3000::capture::loadCaptureToolbarOrderFromConfig()},
                {"toolbarHidden", tools3000::capture::loadCaptureToolbarHiddenFromConfig()},
                {"defaultToolbarOrder", tools3000::capture::defaultCaptureToolbarOrder()}
            };
        });

        mb.registerHandler("capture.getRegionHistory", [buildRegionHistoryStatePayload](const nlohmann::json&) -> nlohmann::json {
            auto payload = buildRegionHistoryStatePayload();
            payload["success"] = true;
            return payload;
        });

        mb.registerHandler("capture.upsertRegionHistory", [persistAndBroadcastRegionHistory, buildRegionHistoryStatePayload](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object()) return {{"success", false}, {"error", "invalid payload"}};
            if (!params.contains("l") || !params.contains("t") || !params.contains("r") || !params.contains("b") ||
                !params["l"].is_number_integer() || !params["t"].is_number_integer() ||
                !params["r"].is_number_integer() || !params["b"].is_number_integer()) {
                return {{"success", false}, {"error", "invalid region coordinates"}};
            }
            const RECT rawRect{
                params["l"].get<LONG>(),
                params["t"].get<LONG>(),
                params["r"].get<LONG>(),
                params["b"].get<LONG>()
            };
            const std::string name = params.value("name", std::string{});
            const bool pinned = params.value("pinned", true);
            const std::string existingId = params.value("id", std::string{});
            const std::string id = CaptureRegionHistory::instance().upsertCustomRegion(
                rawRect, name, pinned, existingId);
            if (id.empty()) {
                return {{"success", false}, {"error", "invalid region size or limit reached"}};
            }
            const bool saved = persistAndBroadcastRegionHistory();
            auto payload = buildRegionHistoryStatePayload();
            payload["success"] = saved;
            payload["id"] = id;
            return payload;
        });

        mb.registerHandler("capture.setRegionPinned", [persistAndBroadcastRegionHistory, buildRegionHistoryStatePayload](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object() || !params.contains("id") || !params["id"].is_string() ||
                !params.contains("pinned") || !params["pinned"].is_boolean()) {
                return {{"success", false}, {"error", "invalid payload"}};
            }
            const bool ok = CaptureRegionHistory::instance().setPinned(
                params["id"].get<std::string>(), params["pinned"].get<bool>());
            if (!ok) return {{"success", false}, {"error", "region not found or pinned limit reached"}};
            const bool saved = persistAndBroadcastRegionHistory();
            auto payload = buildRegionHistoryStatePayload();
            payload["success"] = saved;
            return payload;
        });

        mb.registerHandler("capture.deleteRegion", [persistAndBroadcastRegionHistory, buildRegionHistoryStatePayload](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object() || !params.contains("id") || !params["id"].is_string()) {
                return {{"success", false}, {"error", "invalid payload"}};
            }
            const bool ok = CaptureRegionHistory::instance().removeById(params["id"].get<std::string>());
            if (!ok) return {{"success", false}, {"error", "region not found"}};
            const bool saved = persistAndBroadcastRegionHistory();
            auto payload = buildRegionHistoryStatePayload();
            payload["success"] = saved;
            return payload;
        });

        mb.registerHandler("capture.clearRegionHistory", [persistAndBroadcastRegionHistory, buildRegionHistoryStatePayload](const nlohmann::json& params) -> nlohmann::json {
            const bool includePinned = params.is_object() && params.value("includePinned", false);
            if (includePinned) {
                CaptureRegionHistory::instance().clear();
            } else {
                (void)CaptureRegionHistory::instance().clearUnpinned();
            }
            const bool saved = persistAndBroadcastRegionHistory();
            auto payload = buildRegionHistoryStatePayload();
            payload["success"] = saved;
            payload["regionHistoryCount"] = static_cast<int>(CaptureRegionHistory::instance().size());
            return payload;
        });

        mb.registerHandler("capture.triggerWithRegion", [runOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object()) return {{"success", false}, {"error", "invalid payload"}};
            RECT targetRect{};
            std::string targetName;
            bool found = false;
            if (params.contains("id") && params["id"].is_string()) {
                CaptureRegionEntry entry{};
                if (CaptureRegionHistory::instance().findById(params["id"].get<std::string>(), entry)) {
                    targetRect = entry.rect;
                    targetName = entry.name;
                    found = true;
                }
            }
            if (!found && params.contains("l") && params.contains("t") &&
                params.contains("r") && params.contains("b") &&
                params["l"].is_number_integer() && params["t"].is_number_integer() &&
                params["r"].is_number_integer() && params["b"].is_number_integer()) {
                targetRect = RECT{
                    params["l"].get<LONG>(),
                    params["t"].get<LONG>(),
                    params["r"].get<LONG>(),
                    params["b"].get<LONG>()
                };
                targetName = params.value("name", std::string{});
                found = CaptureRegionHistory::isValidRect(targetRect);
            }
            if (!found) {
                return {{"success", false}, {"error", "region not found"}};
            }
            runOnUiThread([targetRect, targetName]() {
                g_ocrPending.store(false);
                auto opts = configuredCaptureOptions();
                opts.hasInitialRegion = true;
                opts.initialRegion = targetRect;
                opts.initialRegionName = targetName;
                tools3000::capture::ScreenCapture::instance().startCapture(opts);
            });
            return {{"success", true}};
        });

        mb.registerHandler("capture.pickWatermarkImage", [](const nlohmann::json&) -> nlohmann::json {
            const bool isZh = tools3000::core::isUiLanguageChinese();
            tools3000::core::FileDialogRequest req;
            req.mode = tools3000::core::FileDialogMode::OpenFile;
            req.ownerHwnd = GetForegroundWindow();
            req.title = tools3000::core::trWCstrFor(isZh, L"选择水印图片 / 企业 Logo", L"Select Watermark Logo Image");
            req.filters = {
                {tools3000::core::trWCstrFor(isZh, L"图片文件 (*.png;*.webp;*.jpg;*.jpeg;*.bmp)", L"Image Files (*.png;*.webp;*.jpg;*.jpeg;*.bmp)"),
                 L"*.png;*.webp;*.jpg;*.jpeg;*.bmp"},
                {tools3000::core::trWCstrFor(isZh, L"所有文件 (*.*)", L"All Files (*.*)"), L"*.*"},
            };
            const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
            if (!dlgRes.accepted || dlgRes.selectedPath.empty()) {
                return {{"success", false}, {"cancelled", true}};
            }
            const std::string chosenUtf8 = tools3000::core::WinUtils::pathToUtf8(dlgRes.selectedPath);
            tools3000::capture::WatermarkRenderer::pushStudioRecentLogoPath(chosenUtf8);
            return {{"success", true}, {"path", chosenUtf8}};
        });

        mb.registerHandler("capture.updateSettings", [runOnUiThread, persistAndBroadcastRegionHistory](const nlohmann::json& params) -> nlohmann::json {
            const auto inSv = [](std::initializer_list<std::string_view> list, std::string_view v) noexcept {
                for (const auto item : list) {
                    if (item == v) return true;
                }
                return false;
            };
            const auto failJson = [](std::string_view msg) -> nlohmann::json {
                return {{"success", false}, {"error", std::string(msg)}};
            };
            static constexpr std::array<const char*, 5> captureActionShortcutKeys = {
                "shortcutPin", "shortcutOcr", "shortcutTranslate", "shortcutQrCode", "shortcutScrollCapture"
            };
            const auto isCaptureShortcutKey = [](std::string_view k) noexcept {
                for (const char* sc : captureActionShortcutKeys) {
                    if (k == sc) return true;
                }
                return false;
            };
            // 布尔开关集合：音效开关键名取自原生单一事实源，避免与 UI 列表漂移
            static const std::unordered_set<std::string> boolKeys = [] {
                std::unordered_set<std::string> keys = {
                    "saveToFile", "copyToClipboard", "copyAsDropFile", "includeCursor", "showCrosshair", "autoDetectWindow",
                    "showShortcutHints", "autoBypassFullscreen", "beautyShellEnabled", "beautyShellMinimalShadow", "beautyShellMinimalBorder", "copyColorAutoExit", "doubleClickCopyWhileMarking",
                    "watermarkEnabled", "showSizePosition", "showSizeUnit", "scrollAutoStart",
                    "pinToolbarShowAnnotate", "pinToolbarShowOcr", "pinToolbarShowTranslate",
                    "pinShowBorder", "pinShowShadow", "pinAutoFitOversized", "restorePinsOnStartup", "persistHistory", "keepEditableLayers", "pinMiddleClickClose", "contextMenuPinImage", "pinFoldHoverPeek"
                };
                // 截图流程音效开关（贴图/复制/保存/快速保存），键名取自原生单一事实源
                const std::string capturePrefix = "/capture/";
                for (const char* fullKey : tools3000::capture::capture_feedback_sound_keys::kAll) {
                    keys.insert(std::string(fullKey).substr(capturePrefix.size()));
                }
                return keys;
            }();
            if (!params.is_object() || params.empty()) return failJson("no settings supplied");
            const auto currentWm = tools3000::capture::WatermarkRenderer::loadGlobalCaptureConfig();
            for (const auto& [key, value] : params.items()) {
                if (key == "format" && (!value.is_string() || !inSv({"png", "jpg", "jpeg", "webp", "bmp"}, value.get_ref<const std::string&>())))
                    return failJson("invalid image format");
                if (key == "quality" && (!value.is_number_integer() || value.get<int>() < 1 || value.get<int>() > 100))
                    return failJson("quality must be between 1 and 100");
                if (key == "saveDirectory" && (!value.is_string() || value.get_ref<const std::string&>().size() > 32767))
                    return failJson("invalid save directory");
                if (key == "filenameTemplate" && (!value.is_string() || value.get_ref<const std::string&>().size() > 256))
                    return failJson("invalid filenameTemplate");
                if (key == "saveAsFilenameTemplate" && (!value.is_string() || value.get_ref<const std::string&>().size() > 256))
                    return failJson("invalid saveAsFilenameTemplate");
                if (key == "captureDelaySeconds" && (!value.is_number_integer() || value.get<int>() < 1 || value.get<int>() > 10))
                    return failJson("captureDelaySeconds must be between 1 and 10");
                if (key == "beautyShellTheme" && (!value.is_string() || !inSv({
                    "studio_slate", "paper_chalk", "silk_mist", "midnight_graphite", "pure_minimal",
                    "aurora_purple", "sunrise_coral", "emerald_sea", "obsidian_dark", "minimal_light",
                    "airy_glacier", "dusk_mountains", "misty_lake_dawn"
                }, value.get_ref<const std::string&>())))
                    return failJson("invalid beauty shell theme");
                if (key == "beautyShellStyle" && (!value.is_string() || !inSv({"canvas", "macos_window", "minimal_frame", "torn_edge"}, value.get_ref<const std::string&>())))
                    return failJson("invalid beauty shell style");
                if (key == "beautyShellMacTheme" && (!value.is_string() || !inSv({"auto", "light", "dark"}, value.get_ref<const std::string&>())))
                    return failJson("invalid beauty shell mac theme");
                if (key == "beautyShellPadding" && (!value.is_number_integer() || value.get<int>() < kBeautyPaddingAuto || value.get<int>() > 128))
                    return failJson("beauty shell padding must be -1 (auto) or between 0 and 128");
                if (key == "beautyShellRadius" && (!value.is_number_integer() || value.get<int>() < 0 || value.get<int>() > 64))
                    return failJson("beauty shell radius must be between 0 and 64");
                if (key == "beautyShellTornEdges" && (!value.is_number_integer() || value.get<int>() < 1 || value.get<int>() > static_cast<int>(kBeautyTornAll)))
                    return failJson("beauty shell torn edges mask must be between 1 and 15");
                if (key == "watermarkEnabled" && currentWm.policyForced && value.is_boolean() && !value.get<bool>())
                    return failJson("watermark is enforced by enterprise policy");
                if (key == "watermarkMode" && (!value.is_number_integer() || value.get<int>() < 0 || value.get<int>() > 2))
                    return failJson("invalid watermark mode");
                if (key == "watermarkAnchor" && (!value.is_number_integer() || value.get<int>() < 0 || value.get<int>() > 5))
                    return failJson("invalid watermark anchor");
                if (key == "watermarkImagePath" && (!value.is_string() || value.get_ref<const std::string&>().size() > 32767))
                    return failJson("invalid watermark image path");
                if (key == "watermarkText" && (!value.is_string() || value.get_ref<const std::string&>().size() > 512))
                    return failJson("invalid watermark text");
                if (key == "watermarkScale" && (!value.is_number() || value.get<double>() < 0.30 || value.get<double>() > 3.0))
                    return failJson("invalid watermark scale");
                if (key == "watermarkOpacity" && (!value.is_number() || value.get<double>() < 0.04 || value.get<double>() > 1.0))
                    return failJson("invalid watermark opacity");
                if (key == "sizeUnit" && (!value.is_string() || !inSv({"px", "dp"}, value.get_ref<const std::string&>())))
                    return failJson("invalid size unit");
                if (key == "regionHistoryLimit" && (!value.is_number_integer() ||
                    value.get<int>() < static_cast<int>(CaptureRegionHistory::kMinConfigurableEntries) ||
                    value.get<int>() > static_cast<int>(CaptureRegionHistory::kMaxConfigurableEntries)))
                    return failJson("regionHistoryLimit must be between 0 and 50");
                if (key == "regionHistoryKey" && (!value.is_string() || !inSv({"", "R", "`", "F2", "F4"},
                    CaptureRegionHistory::normalizeCycleKeyName(value.get_ref<const std::string&>()))))
                    return failJson("invalid region history shortcut key");
                if (isCaptureShortcutKey(key)) {
                    if (!value.is_string()) {
                        return failJson("invalid capture shortcut");
                    }
                    bool shortcutValid = false;
                    const auto parsedShortcut = parseCaptureActionShortcut(
                        value.get_ref<const std::string&>(), &shortcutValid);
                    if (!shortcutValid) {
                        return failJson("invalid capture shortcut: " + key);
                    }
                    const std::string cfgPath = "/capture/" + key;
                    if (const auto* cmd = bindings::commandByConfigPath(cfgPath)) {
                        const bool zh = tools3000::core::isUiLanguageChinese();
                        // 设置页统一经由 CaptureBindings::validate（背后由 ShortcutScopeArbiter 仲裁）：
                        // 1. 允许设为与全局热键同键（如 F3 贴图，运行期物理隔离）；
                        // 2. 拦截同作用域内部冲突与录屏常驻热键冲突，终结双入口分裂；
                        // 3. 保留设置页对画布单键覆盖的温和提示政策（enforceReservedCanvasKeys = false）。
                        const std::wstring conflictMsg = bindings::validate(
                            *cmd, parsedShortcut, zh, /*enforceReservedCanvasKeys=*/false);
                        if (!conflictMsg.empty()) {
                            return {
                                {"success", false},
                                {"error", tools3000::core::WinUtils::wstringToUtf8(conflictMsg)},
                                {"conflictType", "internal"},
                                {"conflictWith", tools3000::core::WinUtils::wstringToUtf8(conflictMsg)},
                                {"hotkeyKey", key},
                                {"hotkey", parsedShortcut.canonical}
                            };
                        }
                    }
                }
                if (key == "pinDoubleClickAction" && (!value.is_string() || !inSv({"edit", "fold", "close"}, value.get_ref<const std::string&>()))) return failJson("invalid pinDoubleClickAction");
                if (key == "pinFoldThumbnailMode" && (!value.is_string() || !inSv({"smart", "full", "corner"}, value.get_ref<const std::string&>()))) return failJson("invalid pinFoldThumbnailMode");
                if (key == "pinZoomAnchorMode" && (!value.is_string() || !inSv({"cursor", "center", "top_left"}, value.get_ref<const std::string&>()))) return failJson("invalid pinZoomAnchorMode");
                if (key == "pinMiddleClickAction" && (!value.is_string() || !inSv({"reset_scale", "close", "fold"}, value.get_ref<const std::string&>()))) return failJson("invalid pinMiddleClickAction");
                if (key == "pinInteractionMode" && (!value.is_string() || !inSv({"text_first", "drag_first"}, value.get_ref<const std::string&>())))
                    return failJson("invalid pinInteractionMode");
                if (key == "pinToolbarTriggerMode" && (!value.is_string() || !inSv({"hover", "click", "never"}, value.get_ref<const std::string&>())))
                    return failJson("invalid pinToolbarTriggerMode");
                if (key == "pinBorderStyle" && (!value.is_string() || !inSv({"soft_glow", "vivid_glow", "shadow_only", "none"}, value.get_ref<const std::string&>())))
                    return failJson("invalid pinBorderStyle");
                if (key == "pinGroupBarMode" && (!value.is_string() || !inSv({"off", "auto_peek", "always"}, value.get_ref<const std::string&>())))
                    return failJson("invalid pinGroupBarMode");
                if (key == "afterSelectionAction" && (!value.is_string() || !inSv({"toolbar", "copy", "pin", "ocr", "translate"}, value.get_ref<const std::string&>()))) return failJson("invalid afterSelectionAction");
                if (key == "elementDetectGranularity" && (!value.is_string() || !inSv({"standard", "fine"}, value.get_ref<const std::string&>()))) return failJson("invalid elementDetectGranularity");
                if (key == "selectionBorderColor" && (!value.is_string() || !tools3000::core::isValidHexColor(value.get_ref<const std::string&>()))) return failJson("invalid selectionBorderColor");
                if (key == "overlayRenderer" && (!value.is_string() || !inSv({"auto", "dcomp", "software"}, value.get_ref<const std::string&>()))) return failJson("invalid overlayRenderer");
                if (key == "reannotateClipboardPolicy" && (!value.is_string() || !inSv({"append", "replace_base"}, value.get_ref<const std::string&>()))) return failJson("invalid reannotateClipboardPolicy");
                if (key == "toolbarOrder" || key == "toolbarHidden") {
                    if (!value.is_array() || value.size() > 64) {
                        return failJson("invalid " + key);
                    }
                    for (const auto& item : value) {
                        if (!item.is_string() || item.get_ref<const std::string&>().size() > 64) {
                            return failJson("invalid " + key + " item");
                        }
                    }
                }
                if (boolKeys.contains(key) && !value.is_boolean())
                    return failJson(key + " must be boolean");
                if (!inSv({
                        "format", "quality", "saveDirectory", "filenameTemplate", "saveAsFilenameTemplate",
                        "captureDelaySeconds", "beautyShellTheme", "beautyShellStyle", "beautyShellMacTheme",
                        "beautyShellPadding", "beautyShellRadius", "beautyShellTornEdges",
                        "watermarkMode", "watermarkAnchor", "watermarkImagePath", "watermarkText",
                        "watermarkScale", "watermarkOpacity", "sizeUnit", "selectionBorderColor", "regionHistoryLimit",
                        "regionHistoryKey", "pinDoubleClickAction", "pinFoldThumbnailMode",
                        "pinZoomAnchorMode", "pinMiddleClickAction", "pinInteractionMode",
                        "pinToolbarTriggerMode", "pinBorderStyle", "pinGroupBarMode",
                        "afterSelectionAction", "elementDetectGranularity", "overlayRenderer", "reannotateClipboardPolicy", "toolbarOrder", "toolbarHidden"
                    }, key) &&
                    !isCaptureShortcutKey(key) &&
                    !boolKeys.contains(key))
                    return failJson("unsupported setting: " + key);
            }
            nlohmann::json normalizedParams = params;
            if (normalizedParams.contains("contextMenuPinImage")) {
                const bool wantMenu = normalizedParams.at("contextMenuPinImage").get<bool>();
                if (!PinImageContextMenu::syncExplorerContextMenu(wantMenu)) {
                    return failJson("failed to update Explorer context menu");
                }
            }
            if (normalizedParams.contains("pinMiddleClickAction") && !normalizedParams.contains("pinMiddleClickClose")) {
                normalizedParams["pinMiddleClickClose"] =
                    (normalizedParams.at("pinMiddleClickAction").get<std::string>() == "close");
            } else if (normalizedParams.contains("pinMiddleClickClose") && !normalizedParams.contains("pinMiddleClickAction")) {
                const bool closeOnMid = normalizedParams.at("pinMiddleClickClose").get<bool>();
                if (closeOnMid) {
                    normalizedParams["pinMiddleClickAction"] = "close";
                } else {
                    const std::string curAct = tools3000::core::ConfigManager::instance().get<std::string>(
                        "/capture/pinMiddleClickAction", "reset_scale");
                    if (curAct == "close") {
                        normalizedParams["pinMiddleClickAction"] = "reset_scale";
                    }
                }
            }
            bool shortcutsTouched = false;
            if (normalizedParams.contains("regionHistoryKey") && normalizedParams["regionHistoryKey"].is_string()) {
                normalizedParams["regionHistoryKey"] = CaptureRegionHistory::normalizeCycleKeyName(
                    normalizedParams["regionHistoryKey"].get<std::string>());
                shortcutsTouched = true;
            }
            for (const auto& scKey : captureActionShortcutKeys) {
                if (normalizedParams.contains(scKey) && normalizedParams[scKey].is_string()) {
                    bool ok = false;
                    normalizedParams[scKey] = normalizeCaptureActionShortcut(
                        normalizedParams[scKey].get_ref<const std::string&>(), ok);
                    shortcutsTouched = true;
                }
            }
            bool toolbarConfigTouched = false;
            if (normalizedParams.contains("toolbarOrder") && normalizedParams["toolbarOrder"].is_array()) {
                std::vector<std::string> rawOrder;
                rawOrder.reserve(normalizedParams["toolbarOrder"].size());
                for (const auto& item : normalizedParams["toolbarOrder"]) {
                    if (item.is_string()) rawOrder.push_back(item.get<std::string>());
                }
                normalizedParams["toolbarOrder"] = tools3000::capture::normalizeCaptureToolbarOrder(rawOrder);
                toolbarConfigTouched = true;
            }
            if (normalizedParams.contains("toolbarHidden") && normalizedParams["toolbarHidden"].is_array()) {
                std::vector<std::string> rawHidden;
                rawHidden.reserve(normalizedParams["toolbarHidden"].size());
                for (const auto& item : normalizedParams["toolbarHidden"]) {
                    if (item.is_string()) rawHidden.push_back(item.get<std::string>());
                }
                normalizedParams["toolbarHidden"] = tools3000::capture::normalizeCaptureToolbarHidden(rawHidden);
                toolbarConfigTouched = true;
            }
            const bool saved = tools3000::core::ConfigManager::instance().mergePatch(
                {{"capture", normalizedParams}}, "/capture");
            if (saved && toolbarConfigTouched) {
                tools3000::core::MessageBridge::instance().pushEvent("capture:toolbarConfigChanged", {
                    {"toolbarOrder", tools3000::capture::loadCaptureToolbarOrderFromConfig()},
                    {"toolbarHidden", tools3000::capture::loadCaptureToolbarHiddenFromConfig()}
                });
            }
            if (saved) {
                if (normalizedParams.contains("elementDetectGranularity") || normalizedParams.contains("afterSelectionAction")) (void)tools3000::core::MicroGuideState::markGraduated("capture_first_run");
                // 截图流程音效开关变更后立即热重载（音效目录缓存也要清空）
                tools3000::capture::reloadCaptureFeedbackSoundConfig();
                const bool shadowPatched = normalizedParams.contains("pinShowShadow");
                const bool borderPatched = normalizedParams.contains("pinShowBorder");
                const bool borderStylePatched = normalizedParams.contains("pinBorderStyle");
                if (shadowPatched || borderPatched || borderStylePatched || normalizedParams.contains("pinGroupBarMode") ||
                    normalizedParams.contains("pinToolbarShowAnnotate") || normalizedParams.contains("pinToolbarShowOcr") ||
                    normalizedParams.contains("pinToolbarShowTranslate") || normalizedParams.contains("pinToolbarTriggerMode") ||
                    normalizedParams.contains("pinInteractionMode") || normalizedParams.contains("pinFoldThumbnailMode") ||
                    normalizedParams.contains("pinFoldHoverPeek") || normalizedParams.contains("pinZoomAnchorMode")) {
                    runOnUiThread([shadowPatched, borderPatched, borderStylePatched]() {
                        PinWindow::syncGlobalVisualsFromConfig(shadowPatched, borderPatched, borderStylePatched);
                    });
                }
                if (normalizedParams.contains("persistHistory")) {
                    CaptureHistory::instance().setPersistEnabled(normalizedParams.at("persistHistory").get<bool>());
                    CaptureHistory::instance().loadFromDiskIfNeeded();
                }
                if (normalizedParams.contains("restorePinsOnStartup")) PinSessionStore::instance().onStartupRestoreSettingChanged(normalizedParams.at("restorePinsOnStartup").get<bool>());
                if (normalizedParams.contains("autoBypassFullscreen")) {
                    runOnUiThread([]() {
                        syncCaptureFullscreenHotkeysExempt();
                    });
                }
            }
            if (saved && shortcutsTouched) {
                const auto curShortcuts = tools3000::capture::loadCaptureActionShortcutsFromConfig();
                tools3000::core::MessageBridge::instance().pushEvent("capture:shortcutsChanged", {
                    {"shortcutPin", curShortcuts.pin.canonical},
                    {"shortcutOcr", curShortcuts.ocr.canonical},
                    {"shortcutTranslate", curShortcuts.translate.canonical},
                    {"shortcutQrCode", curShortcuts.qrCode.canonical},
                    {"shortcutScrollCapture", curShortcuts.scrollCapture.canonical},
                    {"regionHistoryKey", CaptureRegionHistory::normalizeCycleKeyName(
                        tools3000::core::ConfigManager::instance().get<std::string>("/capture/regionHistoryKey", "R"))}
                });
            }
            if (saved && normalizedParams.contains("regionHistoryLimit")) {
                const int newLimit = normalizedParams.at("regionHistoryLimit").get<int>();
                CaptureRegionHistory::instance().setMaxEntries(static_cast<std::size_t>(newLimit));
                (void)persistAndBroadcastRegionHistory();
            }
            if (saved && params.contains("showShortcutHints")) {
                const bool enabled = params.at("showShortcutHints").get<bool>();
                // 立即刷盘持久化，避免用户关闭快捷键提示栏后快速关机/重启丢失配置 (#519)
                (void)tools3000::core::ConfigManager::instance().flush();
                runOnUiThread([enabled]() {
                    tools3000::capture::CaptureOverlay::instance().setShortcutHintsEnabled(enabled);
                    if (!enabled) {
                        ShortcutHintOverlay::instance().hide();
                    } else if (ScrollCapture::instance().isRunning()) {
                        ShortcutHintOverlay::instance().hide();
                    } else {
                        const auto recordState = ScreenRecorder::instance().state();
                        if (recordState == RecordState::Recording || recordState == RecordState::Paused) {
                            ShortcutHintOverlay::instance().show(
                                recordState == RecordState::Paused
                                    ? ShortcutHintContext::RecordingPaused
                                    : ShortcutHintContext::Recording,
                                {LONG_MIN, LONG_MIN},
                                RecordingIndicator::instance().avoidanceRects());
                        }
                    }
                });
            }
            return {{"success", saved}, {"error", saved ? "" : "failed to persist settings"}};
        });

        mb.registerHandler("recording.getSettings", [](const nlohmann::json&) -> nlohmann::json {
            auto& config = tools3000::core::ConfigManager::instance();
            ensureStudioStageDefaultsV3(config);
            const auto studioWm = tools3000::capture::WatermarkRenderer::loadStudioWatermarkConfig();
            return {
                {"format", config.get<std::string>("/recording/format", "mp4_h264")},
                {"fps", config.get<int>("/recording/fps", 30)},
                {"bitrate", config.get<int>("/recording/bitrate", 8)},
                {"includeCursor", config.get<bool>("/recording/includeCursor", true)},
                {"showClickEffects", config.get<bool>("/recording/showClickEffects", false)},
                {"showClickZoom", config.get<bool>("/recording/showClickZoom", true)},
                {"includeKeycast", config.get<bool>("/recording/includeKeycast", true)},
                {"captureSystemAudio", config.get<bool>("/recording/captureSystemAudio", kDefaultCaptureSystemAudio)},
                {"captureMicrophone", config.get<bool>("/recording/captureMicrophone", kDefaultCaptureMicrophone)},
                {"systemAudioDeviceId", config.get<std::string>("/recording/systemAudioDeviceId", "")},
                {"microphoneDeviceId", config.get<std::string>("/recording/microphoneDeviceId", "")},
                {"systemAudioVolume", config.get<int>("/recording/systemAudioVolume", 100)},
                {"microphoneVolume", config.get<int>("/recording/microphoneVolume", 100)},
                {"countdownSeconds", config.get<int>("/recording/countdownSeconds", 3)},
                {"gifShowProgressBar", config.get<bool>("/recording/gifShowProgressBar", false)},
                {"gifLoopCount", std::clamp(config.get<int>("/recording/gifLoopCount", 0), -1, 100)},
                {"experimentalGpuEncoding", config.get<bool>("/recording/experimentalGpuEncoding", false)},
                {"encoderMode", config.get<std::string>("/recording/encoderMode", "auto")},
                {"voiceEnhance", config.get<bool>("/recording/voiceEnhance", true)},
                {"hideDesktopIcons", config.get<bool>("/recording/hideDesktopIcons", false)},
                {"hideTaskbar", config.get<bool>("/recording/hideTaskbar", false)},
                {"typingAutoZoom", config.get<bool>("/recording/typingAutoZoom", false)},
                {"hideIndicatorInCapture", config.get<bool>("/recording/hideIndicatorInCapture", true)},
                {"studioMode", config.get<bool>("/recording/studioMode", true)},
                {"studioAutoZoom", config.get<bool>("/recording/studioAutoZoom", true)},
                {"studioZoomMode", config.get<int>("/recording/studioZoomMode", 1)},
                {"studioZoomFactor", config.get<double>("/recording/studioZoomFactor", 1.32)},
                {"studioZoomPacing", config.get<double>("/recording/studioZoomPacing", 0.32)},
                {"studioZoomSensitivity", config.get<double>("/recording/studioZoomSensitivity", 0.32)},
                {"studioFocusSpotlightDim", config.get<double>("/recording/studioFocusSpotlightDim", 0.18)},
                {"studioLockCameraHold", config.get<bool>("/recording/studioLockCameraHold", true)},
                {"studioSmoothCursor", config.get<bool>("/recording/studioSmoothCursor", true)},
                {"studioCursorScale", config.get<double>("/recording/studioCursorScale", 1.35)},
                {"studioAutoFrame", config.get<bool>("/recording/studioAutoFrame", true)},
                {"studioPaddingRatio", config.get<double>("/recording/studioPaddingRatio", 0.092)},
                {"studioInsetBorder", config.get<double>("/recording/studioInsetBorder", 7.0)},
                {"studioTheme", config.get<std::string>("/recording/studioTheme", "mesh_champagne_gold")},
                {"studioAutoCaptions", config.get<bool>("/recording/studioAutoCaptions", false)},
                {"studioBgBlur", config.get<double>("/recording/studioBgBlur", 0.0)},
                {"studioShadow", config.get<double>("/recording/studioShadow", 0.72)},
                {"studioCornerRadius", config.get<double>("/recording/studioCornerRadius", 18.0)},
                {"studioMotionBlur", config.get<bool>("/recording/studioMotionBlur", false)},
                {"studioCursorHalo", config.get<bool>("/recording/studioCursorHalo", false)},
                {"studioClickStyle", config.get<int>("/recording/studioClickStyle", 0)},
                {"studioCustomBg", config.get<std::string>("/recording/studioCustomBg", "")},
                {"studioExportFormat", std::clamp(config.get<int>("/recording/studioExport/format", 0), 0, 5)},
                {"studioExportResolution", std::clamp(config.get<int>("/recording/studioExport/resolution", 3), 0, 6)},
                {"studioExportAutoClose", config.get<bool>("/recording/studioExport/autoClose", false)},
                {"studioWatermarkEnabled", studioWm.enabled},
                {"studioWatermarkMode", static_cast<int>(studioWm.mode)},
                {"studioWatermarkImagePath", studioWm.imagePathUtf8},
                {"studioWatermarkText", studioWm.textTemplate},
                {"studioWatermarkAnchor", static_cast<int>(studioWm.anchor)},
                {"studioWatermarkScale", static_cast<double>(studioWm.scale)},
                {"studioWatermarkOpacity", static_cast<double>(studioWm.opacity)},
                {"studioWatermarkPolicyForced", studioWm.policyForced},
                {"saveDirectory", config.get<std::string>(
                    "/recording/saveDirectory", config.get<std::string>("/recording/savePath", ""))}
            };
        });

        mb.registerHandler("recording.startOverlay", [runOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            auto& recorder = ScreenRecorder::instance();
            if (recorder.state() != RecordState::Idle || recorder.isStopping()) {
                return {{"success", false}, {"error", "recording_already_active"}};
            }
            const std::string modeStr = params.is_object() ? params.value("mode", "region") : "region";
            RecordScopeMode scope = RecordScopeMode::Region;
            if (modeStr == "window") {
                scope = RecordScopeMode::Window;
            } else if (modeStr == "fullscreen") {
                scope = RecordScopeMode::Fullscreen;
            }
            runOnUiThread([scope]() {
                const auto opts = configuredCaptureOptions();
                auto& overlay = CaptureOverlay::instance();
                overlay.setRecordCallback(startRecordingForRegion);
                overlay.startSelection(opts, OverlayMode::RecordRegion, scope);
            });
            return {{"success", true}, {"mode", modeStr}};
        });

        mb.registerHandler("recording.getEncoderCapabilities", [](const nlohmann::json&) -> nlohmann::json {
            return tools3000::capture::rpc_helpers::serializeEncoderCapabilities(
                tools3000::capture::ScreenRecorder::encoderCapabilities());
        });

        mb.registerHandler("recording.getCapabilities", [](const nlohmann::json&) -> nlohmann::json {
            return tools3000::capture::rpc_helpers::serializeRecordingCapabilities(
                tools3000::capture::ScreenRecorder::capabilities());
        });

        mb.registerHandler("recording.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
            static const std::unordered_set<std::string> formats = {"mp4_h264", "mp4_h265", "webm_vp9", "gif"};
            static const std::unordered_set<std::string> encoderModes = {"auto", "hardware", "software"};
            static const std::unordered_set<int> countdowns = {0, 3, 5, 10};
            if (!params.is_object() || params.empty()) return {{"success", false}, {"error", "no settings supplied"}};
            auto curStudioWm = tools3000::capture::WatermarkRenderer::loadStudioWatermarkConfig();
            bool studioWmChanged = false;
            nlohmann::json directParams = nlohmann::json::object();

            for (const auto& [key, value] : params.items()) {
                if (key == "format" && (!value.is_string() || !formats.contains(value.get<std::string>())))
                    return {{"success", false}, {"error", "invalid recording format"}};
                if (key == "encoderMode" && (!value.is_string() || !encoderModes.contains(value.get<std::string>())))
                    return {{"success", false}, {"error", "invalid encoderMode"}};
                if (key == "fps" && (!value.is_number_integer() || value.get<int>() < 1 || value.get<int>() > 120))
                    return {{"success", false}, {"error", "fps must be between 1 and 120"}};
                if (key == "bitrate" && (!value.is_number_integer() || value.get<int>() < 1 || value.get<int>() > 100))
                    return {{"success", false}, {"error", "bitrate must be between 1 and 100"}};
                if (key == "countdownSeconds" && (!value.is_number_integer() ||
                    !countdowns.contains(value.get<int>())))
                    return {{"success", false}, {"error", "countdown must be 0, 3, 5, or 10 seconds"}};
                if (key == "gifLoopCount" && (!value.is_number_integer() ||
                    value.get<int>() < -1 || value.get<int>() > 100))
                    return {{"success", false}, {"error", "gifLoopCount must be between -1 and 100"}};
                if (key == "saveDirectory" && (!value.is_string() || value.get_ref<const std::string&>().size() > 32767))
                    return {{"success", false}, {"error", "invalid save directory"}};
                if (key == "filenameTemplate" && (!value.is_string() || value.get_ref<const std::string&>().size() > 256))
                    return {{"success", false}, {"error", "invalid filenameTemplate"}};
                if (key == "saveAsFilenameTemplate" && (!value.is_string() || value.get_ref<const std::string&>().size() > 256))
                    return {{"success", false}, {"error", "invalid saveAsFilenameTemplate"}};
                if (key == "captureDelaySeconds" && (!value.is_number_integer() || value.get<int>() < 1 || value.get<int>() > 10))
                    return {{"success", false}, {"error", "captureDelaySeconds must be between 1 and 10"}};
                if ((key == "systemAudioDeviceId" || key == "microphoneDeviceId") &&
                    (!value.is_string() || value.get_ref<const std::string&>().size() > 2048))
                    return {{"success", false}, {"error", "invalid audio device id"}};
                if ((key == "systemAudioVolume" || key == "microphoneVolume") &&
                    (!value.is_number_integer() || value.get<int>() < 0 || value.get<int>() > 200))
                    return {{"success", false}, {"error", "audio volume must be between 0 and 200"}};
                if (key == "studioTheme" && (!value.is_string() ||
                    tools3000::capture::StudioBackdropCatalog::findByKey(value.get<std::string>()) == nullptr))
                    return {{"success", false}, {"error", "invalid studioTheme"}};
                if (key == "studioPaddingRatio" && (!value.is_number() || value.get<double>() < 0.0 || value.get<double>() > 0.22))
                    return {{"success", false}, {"error", "studioPaddingRatio must be between 0 and 0.22"}};
                if (key == "studioInsetBorder" && (!value.is_number() || value.get<double>() < 0.0 || value.get<double>() > 16.0))
                    return {{"success", false}, {"error", "studioInsetBorder must be between 0 and 16"}};
                if (key == "studioZoomFactor" && (!value.is_number() || value.get<double>() < 1.0 || value.get<double>() > 2.8))
                    return {{"success", false}, {"error", "studioZoomFactor must be between 1.0 and 2.8"}};
                if (key == "studioZoomPacing" && (!value.is_number() || value.get<double>() < 0.0 || value.get<double>() > 1.0))
                    return {{"success", false}, {"error", "studioZoomPacing must be between 0 and 1"}};
                if (key == "studioZoomSensitivity" && (!value.is_number() || value.get<double>() < 0.0 || value.get<double>() > 1.0))
                    return {{"success", false}, {"error", "studioZoomSensitivity must be between 0 and 1"}};
                if (key == "studioFocusSpotlightDim" && (!value.is_number() || value.get<double>() < 0.0 || value.get<double>() > 0.65))
                    return {{"success", false}, {"error", "studioFocusSpotlightDim must be between 0 and 0.65"}};
                if (key == "studioLockCameraHold" && !value.is_boolean())
                    return {{"success", false}, {"error", "studioLockCameraHold must be a boolean"}};
                if (key == "studioCursorScale" && (!value.is_number() || value.get<double>() < 0.8 || value.get<double>() > 2.2))
                    return {{"success", false}, {"error", "studioCursorScale must be between 0.8 and 2.2"}};
                if (key == "studioZoomMode" && (!value.is_number_integer() || value.get<int>() < 0 || value.get<int>() > 2))
                    return {{"success", false}, {"error", "studioZoomMode must be 0, 1, or 2"}};
                if (key == "studioClickStyle" && (!value.is_number_integer() || value.get<int>() < 0 || value.get<int>() > 3))
                    return {{"success", false}, {"error", "studioClickStyle must be between 0 and 3"}};
                if (key == "studioBgBlur" && (!value.is_number() || value.get<double>() < 0.0 || value.get<double>() > 40.0))
                    return {{"success", false}, {"error", "studioBgBlur must be between 0 and 40"}};
                if (key == "studioShadow" && (!value.is_number() || value.get<double>() < 0.0 || value.get<double>() > 1.0))
                    return {{"success", false}, {"error", "studioShadow must be between 0 and 1"}};
                if (key == "studioCornerRadius" && (!value.is_number() || value.get<double>() < 0.0 || value.get<double>() > 48.0))
                    return {{"success", false}, {"error", "studioCornerRadius must be between 0 and 48"}};
                if (key == "studioCustomBg" && (!value.is_string() || value.get_ref<const std::string&>().size() > 32767))
                    return {{"success", false}, {"error", "invalid studioCustomBg"}};
                if (key == "studioExportFormat") {
                    if (!value.is_number_integer() || value.get<int>() < 0 || value.get<int>() > 5)
                        return {{"success", false}, {"error", "invalid studioExportFormat"}};
                    continue;
                }
                if (key == "studioExportResolution") {
                    if (!value.is_number_integer() || value.get<int>() < 0 || value.get<int>() > 6)
                        return {{"success", false}, {"error", "invalid studioExportResolution"}};
                    continue;
                }
                if (key == "studioExportAutoClose") {
                    if (!value.is_boolean())
                        return {{"success", false}, {"error", "studioExportAutoClose must be boolean"}};
                    continue;
                }
                if (key == "studioWatermarkEnabled") {
                    if (!value.is_boolean())
                        return {{"success", false}, {"error", "studioWatermarkEnabled must be boolean"}};
                    if (curStudioWm.policyForced && !value.get<bool>())
                        return {{"success", false}, {"error", "watermark is enforced by enterprise policy"}};
                    curStudioWm.enabled = value.get<bool>();
                    studioWmChanged = true;
                    continue;
                }
                if (key == "studioWatermarkMode") {
                    if (!value.is_number_integer() || value.get<int>() < 0 || value.get<int>() > 2)
                        return {{"success", false}, {"error", "invalid studioWatermarkMode"}};
                    curStudioWm.mode = static_cast<tools3000::capture::WatermarkMode>(value.get<int>());
                    studioWmChanged = true;
                    continue;
                }
                if (key == "studioWatermarkAnchor") {
                    if (!value.is_number_integer() || value.get<int>() < 0 || value.get<int>() > 5)
                        return {{"success", false}, {"error", "invalid studioWatermarkAnchor"}};
                    curStudioWm.anchor = static_cast<tools3000::capture::WatermarkAnchor>(value.get<int>());
                    studioWmChanged = true;
                    continue;
                }
                if (key == "studioWatermarkImagePath") {
                    if (!value.is_string() || value.get_ref<const std::string&>().size() > 32767)
                        return {{"success", false}, {"error", "invalid studioWatermarkImagePath"}};
                    curStudioWm.imagePathUtf8 = value.get<std::string>();
                    studioWmChanged = true;
                    continue;
                }
                if (key == "studioWatermarkText") {
                    if (!value.is_string() || value.get_ref<const std::string&>().size() > 512)
                        return {{"success", false}, {"error", "invalid studioWatermarkText"}};
                    curStudioWm.textTemplate = value.get<std::string>();
                    studioWmChanged = true;
                    continue;
                }
                if (key == "studioWatermarkScale") {
                    if (!value.is_number() || value.get<double>() < 0.30 || value.get<double>() > 3.0)
                        return {{"success", false}, {"error", "invalid studioWatermarkScale"}};
                    curStudioWm.scale = std::clamp(static_cast<float>(value.get<double>()), 0.35f, 2.80f);
                    studioWmChanged = true;
                    continue;
                }
                if (key == "studioWatermarkOpacity") {
                    if (!value.is_number() || value.get<double>() < 0.04 || value.get<double>() > 1.0)
                        return {{"success", false}, {"error", "invalid studioWatermarkOpacity"}};
                    curStudioWm.opacity = std::clamp(static_cast<float>(value.get<double>()), 0.04f, 1.00f);
                    studioWmChanged = true;
                    continue;
                }
                if ((key == "includeCursor" || key == "showClickEffects" ||
                     key == "showClickZoom" || key == "includeKeycast" ||
                     key == "captureSystemAudio" || key == "captureMicrophone" ||
                     key == "experimentalGpuEncoding" ||
                     key == "voiceEnhance" || key == "hideDesktopIcons" ||
                     key == "hideTaskbar" || key == "typingAutoZoom" ||
                     key == "hideIndicatorInCapture" ||
                     key == "studioMode" || key == "studioAutoZoom" ||
                     key == "studioSmoothCursor" || key == "studioAutoFrame" ||
                     key == "studioAutoCaptions" || key == "studioMotionBlur" ||
                     key == "studioCursorHalo" || key == "gifShowProgressBar") &&
                    !value.is_boolean())
                    return {{"success", false}, {"error", key + " must be boolean"}};
                if (key != "format" && key != "encoderMode" && key != "fps" && key != "bitrate" && key != "saveDirectory" &&
                    key != "countdownSeconds" && key != "gifShowProgressBar" && key != "gifLoopCount" &&
                    key != "includeCursor" && key != "showClickEffects" &&
                    key != "showClickZoom" && key != "includeKeycast" &&
                    key != "captureSystemAudio" && key != "captureMicrophone" &&
                    key != "experimentalGpuEncoding" &&
                    key != "voiceEnhance" && key != "hideDesktopIcons" &&
                    key != "hideTaskbar" && key != "typingAutoZoom" &&
                    key != "hideIndicatorInCapture" &&
                    key != "studioMode" && key != "studioAutoZoom" && key != "studioZoomMode" &&
                    key != "studioZoomFactor" && key != "studioZoomPacing" &&
                    key != "studioZoomSensitivity" && key != "studioFocusSpotlightDim" &&
                    key != "studioLockCameraHold" && key != "studioSmoothCursor" &&
                    key != "studioCursorScale" && key != "studioAutoFrame" &&
                    key != "studioPaddingRatio" && key != "studioInsetBorder" &&
                    key != "studioTheme" && key != "studioAutoCaptions" &&
                    key != "studioBgBlur" && key != "studioShadow" &&
                    key != "studioCornerRadius" && key != "studioMotionBlur" &&
                    key != "studioCursorHalo" && key != "studioClickStyle" && key != "studioCustomBg" &&
                    key != "systemAudioDeviceId" && key != "microphoneDeviceId" &&
                    key != "systemAudioVolume" && key != "microphoneVolume")
                    return {{"success", false}, {"error", "unsupported setting: " + key}};
                directParams[key] = value;
            }

            bool saved = true;
            if (!directParams.empty()) {
                saved = tools3000::core::ConfigManager::instance().mergePatch(
                    {{"recording", directParams}}, "/recording");
            }
            if (saved) {
                auto& cm = tools3000::core::ConfigManager::instance();
                if (params.contains("studioExportFormat")) {
                    cm.set<int>("/recording/studioExport/format", params.at("studioExportFormat").get<int>());
                    cm.set<bool>("/recording/studioExport/savePrefs", true);
                }
                if (params.contains("studioExportResolution")) {
                    cm.set<int>("/recording/studioExport/resolution", params.at("studioExportResolution").get<int>());
                    cm.set<bool>("/recording/studioExport/savePrefs", true);
                }
                if (params.contains("studioExportAutoClose")) {
                    cm.set<bool>("/recording/studioExport/autoClose", params.at("studioExportAutoClose").get<bool>());
                }
                if (studioWmChanged) {
                    tools3000::capture::WatermarkRenderer::saveStudioWatermarkConfig(curStudioWm);
                    if (!curStudioWm.imagePathUtf8.empty()) {
                        tools3000::capture::WatermarkRenderer::pushStudioRecentLogoPath(curStudioWm.imagePathUtf8);
                    }
                }
            }
            if (saved && params.contains("format")) {
                const auto fmt = params.at("format").get<std::string>();
                if (fmt != "gif") {
                    // 记忆最近选择的非 GIF 视频编码器，确保录屏工具栏切到 GIF 后再切回视频时 100% 恢复原编码器
                    tools3000::core::ConfigManager::instance().set<std::string>("/recording/videoFormat", fmt);
                }
            }
            if (saved && (params.contains("systemAudioVolume") ||
                          params.contains("microphoneVolume"))) {
                auto& config = tools3000::core::ConfigManager::instance();
                ScreenRecorder::instance().setAudioVolumes(
                    std::clamp(config.get<int>("/recording/systemAudioVolume", 100), 0, 200) / 100.0f,
                    std::clamp(config.get<int>("/recording/microphoneVolume", 100), 0, 200) / 100.0f);
            }
            if (saved && params.contains("hideIndicatorInCapture")) {
                tools3000::core::MainThreadDispatcher::instance().post([]() {
                    RecordingIndicator::instance().refreshCaptureAffinity();
                });
            }
            return {{"success", saved}, {"error", saved ? "" : "failed to persist settings"}};
        });

        mb.registerHandler("recording.resetEncoderCache", [](const nlohmann::json&) -> nlohmann::json {
            tools3000::capture::RecordEncoderProbeCache::instance().clearAll();
            return {{"success", true}};
        });

        mb.registerHandler("ocr.getSettings", [](const nlohmann::json&) -> nlohmann::json {
            auto& config = tools3000::core::ConfigManager::instance();
            const auto pres = loadOcrCapturePresentation(config);
            const auto vlmOwn = tools3000::ocr::OcrEngine::loadCustomVlmConfig(/*resolveSharedCreds=*/false);
            const auto vlmEffective = tools3000::ocr::OcrEngine::loadCustomVlmConfig(/*resolveSharedCreds=*/true);
            return {
                {"engine", config.get<std::string>("/ocr/engine", "auto")},
                {"computeBackend", tools3000::worker::normalizeOcrComputeBackend(config.get<std::string>("/ocr/computeBackend", "auto"))},
                {"workerIdleMinutes", tools3000::worker::normalizeOcrWorkerIdleMinutes(config.get<int>("/ocr/workerIdleMinutes", tools3000::worker::Constants::kOcrWorkerIdleMinutesAuto))},
                {"modelTier", config.get<std::string>("/ocr/modelTier", "mobile")},
                {"scriptMode", config.get<std::string>("/ocr/scriptMode", "auto")},
                {"language", config.get<std::string>("/ocr/language", "auto")},
                {"copyResult", config.get<bool>("/ocr/copyResult", true)},
                {"showResultWindow", config.get<bool>("/ocr/showResultWindow", true)},
                {"liveTextOnPin", config.get<bool>("/ocr/liveTextOnPin", true)},
                {"pinLiveTextOnCapture", pres == OcrCapturePresentation::Pin},
                {"capturePresentation", ocrCapturePresentationToString(pres)},
                {"lineBreakMode", loadOcrLineBreakMode(config)},
                {"resultViewMode", config.get<std::string>("/ocr/resultViewMode", "inplace")},
                {"inPlaceCanvasStyle", config.get<std::string>("/ocr/inPlaceCanvasStyle", "overlay")},
                {"rememberResultWindowSize", config.get<bool>("/ocr/rememberResultWindowSize", true)},
                {"resultWindowPlacementMode", [&]() { const auto m = config.get<std::string>("/ocr/resultWindowPlacementMode", "remember"); return (m == "remember" || m == "center" || m == "near_anchor") ? m : std::string("remember"); }()},
                {"customVlmEnabled", vlmOwn.enabled},
                {"customVlmBaseUrl", vlmOwn.baseUrl},
                {"customVlmModel", vlmOwn.model},
                {"hasCustomVlmApiKey", !vlmOwn.apiKey.empty()},
                {"customVlmApiKeyMasked", tools3000::core::translate::TranslationService::maskApiKeyForUi(vlmOwn.apiKey)},
                {"customVlmFallbackLocal", vlmOwn.fallbackLocal},
                {"customVlmReuseTranslateCreds", vlmOwn.reuseTranslateCreds},
                {"customVlmTimeoutMs", vlmOwn.timeoutMs},
                {"customVlmConfigured", tools3000::ocr::OcrEngine::isCustomVlmConfigReady(vlmEffective)},
                {"contextMenuOcrImage", tools3000::core::ShellIntegrationManager::isActionRegisteredInRegistry(tools3000::core::ShellContextAction::OcrImage)}
            };
        });

        mb.registerHandler("ocr.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object() || params.empty()) return {{"success", false}, {"error", "no settings supplied"}};
            auto trimStr = [](std::string s) -> std::string {
                size_t b = 0;
                while (b < s.size() && std::isspace(static_cast<unsigned char>(s[b]))) ++b;
                size_t e = s.size();
                while (e > b && std::isspace(static_cast<unsigned char>(s[e - 1]))) --e;
                return s.substr(b, e - b);
            };

            nlohmann::json normalized = nlohmann::json::object();
            bool touchedCustomVlm = false;
            for (const auto& [key, value] : params.items()) {
                if (key == "copyResult" || key == "showResultWindow" ||
                    key == "liveTextOnPin" || key == "pinLiveTextOnCapture" ||
                    key == "rememberResultWindowSize") {
                    if (!value.is_boolean())
                        return {{"success", false}, {"error", "invalid boolean OCR setting: " + key}};
                    normalized[key] = value;
                } else if (key == "customVlmEnabled" || key == "customVlmFallbackLocal" ||
                           key == "customVlmReuseTranslateCreds") {
                    if (!value.is_boolean())
                        return {{"success", false}, {"error", "invalid boolean OCR setting: " + key}};
                    normalized[key] = value;
                    touchedCustomVlm = true;
                } else if (key == "clearCustomVlmApiKey") {
                    if (!value.is_boolean())
                        return {{"success", false}, {"error", "invalid boolean OCR setting: clearCustomVlmApiKey"}};
                    if (value.get<bool>()) {
                        normalized["customVlmApiKeyEnc"] = "";
                        normalized["customVlmApiKey"] = "";
                        touchedCustomVlm = true;
                    }
                } else if (key == "customVlmBaseUrl") {
                    if (!value.is_string())
                        return {{"success", false}, {"error", "invalid OCR customVlmBaseUrl"}};
                    const std::string trimmedUrl = trimStr(value.get<std::string>());
                    if (!trimmedUrl.empty()) {
                        std::string fullUrl;
                        if (!tools3000::core::translate::TranslationService::normalizeOpenAiChatUrl(trimmedUrl, fullUrl)) {
                            return {{"success", false}, {"error", "invalid customVlmBaseUrl (must be http:// or https://)"}};
                        }
                    }
                    normalized["customVlmBaseUrl"] = trimmedUrl;
                    touchedCustomVlm = true;
                } else if (key == "customVlmModel") {
                    if (!value.is_string())
                        return {{"success", false}, {"error", "invalid OCR customVlmModel"}};
                    // 完全自由文本，不写死任何服务商或模型名称
                    normalized["customVlmModel"] = trimStr(value.get<std::string>());
                    touchedCustomVlm = true;
                } else if (key == "customVlmApiKey") {
                    if (!value.is_string())
                        return {{"success", false}, {"error", "invalid OCR customVlmApiKey"}};
                    const std::string rawKey = trimStr(value.get<std::string>());
                    if (rawKey.empty()) {
                        normalized["customVlmApiKeyEnc"] = "";
                    } else {
                        normalized["customVlmApiKeyEnc"] =
                            tools3000::core::translate::TranslationService::protectSecretForStorage(rawKey);
                    }
                    // 绝不明文持久化 API Key，同时清理任何历史明文键
                    normalized["customVlmApiKey"] = "";
                    touchedCustomVlm = true;
                } else if (key == "customVlmTimeoutMs") {
                    if (!value.is_number_integer())
                        return {{"success", false}, {"error", "invalid OCR customVlmTimeoutMs"}};
                    normalized["customVlmTimeoutMs"] = std::clamp(value.get<int>(), 3000, 60000);
                    touchedCustomVlm = true;
                } else if (key == "capturePresentation") {
                    if (!value.is_string() || !isValidOcrPresentationString(value.get<std::string>()))
                        return {{"success", false}, {"error", "unsupported OCR capturePresentation"}};
                    const std::string p = value.get<std::string>();
                    normalized["capturePresentation"] = p;
                    normalized["pinLiveTextOnCapture"] = (p == "pin");
                    normalized["showResultWindow"] = (p != "silent_copy");
                } else if (key == "lineBreakMode") {
                    if (!value.is_string())
                        return {{"success", false}, {"error", "invalid OCR lineBreakMode"}};
                    const std::string lbm = value.get<std::string>();
                    if (!tools3000::ocr::OcrEngine::isValidLineBreakMode(lbm))
                        return {{"success", false}, {"error", "unsupported OCR lineBreakMode: " + lbm}};
                    normalized["lineBreakMode"] = lbm;
                } else if (key == "resultViewMode") {
                    if (!value.is_string())
                        return {{"success", false}, {"error", "invalid OCR resultViewMode"}};
                    const std::string vm = value.get<std::string>();
                    if (vm != "inplace" && vm != "split" && vm != "text")
                        return {{"success", false}, {"error", "unsupported OCR resultViewMode: " + vm}};
                    normalized["resultViewMode"] = vm;
                } else if (key == "inPlaceCanvasStyle") {
                    if (!value.is_string())
                        return {{"success", false}, {"error", "invalid OCR inPlaceCanvasStyle"}};
                    const std::string st = value.get<std::string>();
                    if (st != "overlay" && st != "clean")
                        return {{"success", false}, {"error", "unsupported OCR inPlaceCanvasStyle: " + st}};
                    normalized["inPlaceCanvasStyle"] = st;
                } else if (key == "resultWindowPlacementMode") {
                    if (!value.is_string()) return {{"success", false}, {"error", "invalid OCR resultWindowPlacementMode"}};
                    const std::string pm = value.get<std::string>();
                    if (pm != "remember" && pm != "center" && pm != "near_anchor") return {{"success", false}, {"error", "unsupported OCR resultWindowPlacementMode: " + pm}};
                    normalized["resultWindowPlacementMode"] = pm;
                } else if (key == "language") {
                    if (!value.is_string() || value.get<std::string>().empty())
                        return {{"success", false}, {"error", "invalid OCR language"}};
                    normalized["language"] = value;
                } else if (key == "engine") {
                    if (!value.is_string()) return {{"success", false}, {"error", "invalid OCR engine"}};
                    const std::string eng = value.get<std::string>();
                    if (eng != "auto" && eng != "ppocr_v4" && eng != "windows") return {{"success", false}, {"error", "unsupported OCR engine: " + eng}};
                    normalized["engine"] = eng;
                } else if (key == "computeBackend") {
                    if (!value.is_string() || !tools3000::worker::isValidOcrComputeBackendInput(value.get<std::string>()))
                        return {{"success", false}, {"error", "unsupported OCR computeBackend"}};
                    normalized["computeBackend"] = tools3000::worker::normalizeOcrComputeBackend(value.get<std::string>());
                } else if (key == "workerIdleMinutes") {
                    if (!value.is_number_integer()) return {{"success", false}, {"error", "invalid OCR workerIdleMinutes"}};
                    normalized["workerIdleMinutes"] = tools3000::worker::normalizeOcrWorkerIdleMinutes(value.get<int>());
                } else if (key == "modelTier") {
                    if (!value.is_string()) return {{"success", false}, {"error", "invalid OCR modelTier"}};
                    const std::string tier = value.get<std::string>();
                    if (tier != "mobile" && tier != "server") return {{"success", false}, {"error", "unsupported OCR modelTier: " + tier}};
                    normalized["modelTier"] = tier;
                } else if (key == "scriptMode") {
                    if (!value.is_string()) return {{"success", false}, {"error", "invalid OCR scriptMode"}};
                    const std::string sm = value.get<std::string>();
                    if (sm != "auto" && sm != "cjk" && sm != "japan" && sm != "korean" && sm != "cyrillic" && sm != "latin" && sm != "arabic" && sm != "thai")
                        return {{"success", false}, {"error", "unsupported OCR scriptMode: " + sm}};
                    normalized["scriptMode"] = sm;
                } else if (key == "contextMenuOcrImage") {
                    if (!value.is_boolean()) return {{"success", false}, {"error", "invalid boolean OCR setting: contextMenuOcrImage"}};
                    if (!tools3000::core::ShellIntegrationManager::setActionEnabled(tools3000::core::ShellContextAction::OcrImage, value.get<bool>()))
                        return {{"success", false}, {"error", "failed to sync OCR explorer context menu"}};
                    normalized[key] = value;
                } else {
                    return {{"success", false}, {"error", "unsupported OCR setting: " + key}};
                }
            }
            // 向后兼容旧客户端仅更新 pinLiveTextOnCapture / showResultWindow 的场景
            if (!params.contains("capturePresentation")) {
                if (params.contains("pinLiveTextOnCapture")) {
                    normalized["capturePresentation"] = params["pinLiveTextOnCapture"].get<bool>() ? "pin" : "workbench";
                } else if (params.contains("showResultWindow") && !params["showResultWindow"].get<bool>()) {
                    normalized["capturePresentation"] = "silent_copy";
                }
            }
            const bool saved = tools3000::core::ConfigManager::instance().mergePatch({{"ocr", normalized}}, "/ocr");
            if (saved && params.contains("modelTier")) {
                tools3000::ocr::DeepOcrEngine::instance().releaseLoadedModels();
            }
            if (saved && (params.contains("computeBackend") || params.contains("workerIdleMinutes"))) {
                tools3000::ocr::OcrWorkerClient::instance().applyComputeOrIdleSettingsChange(
                    params.contains("computeBackend"),
                    normalized.value("computeBackend", std::string{}),
                    params.contains("workerIdleMinutes"));
            }
            if (saved && (touchedCustomVlm || params.contains("engine") || params.contains("language"))) {
                tools3000::ocr::OcrEngine::instance().clearCache();
            }
            return {{"success", saved}, {"error", saved ? "" : "failed to persist settings"}};
        });

        mb.registerHandler("translate.getSettings", [](const nlohmann::json&) -> nlohmann::json {
            return translate_bridge::serializeTranslateSettings(
                tools3000::core::translate::TranslationService::instance().loadSettings());
        });

        mb.registerHandler("translate.updateSettings", [](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object() || params.empty()) {
                return {{"success", false}, {"error", "no settings supplied"}};
            }
            auto next = tools3000::core::translate::TranslationService::instance().loadSettings();
            std::string err;
            if (!translate_bridge::applyTranslateParams(next, params, err)) {
                return {{"success", false}, {"error", err}};
            }
            bool saved = tools3000::core::translate::TranslationService::instance().saveSettings(next);
            if (saved && params.contains("capturePresentation") && params["capturePresentation"].is_string()) {
                saved = tools3000::core::ConfigManager::instance().set(
                    kTranslatePresentationConfigKey, params["capturePresentation"].get<std::string>());
            }
            if (saved && params.contains("zhConvertProfile") && params["zhConvertProfile"].is_string()) {
                saved = tools3000::core::ConfigManager::instance().set(
                    "/translate/zhConvertProfile", params["zhConvertProfile"].get<std::string>());
            }
            const auto reloaded = tools3000::core::translate::TranslationService::instance().loadSettings();
            const auto serialized = translate_bridge::serializeTranslateSettings(reloaded);
            if (saved) {
                tools3000::core::EventBus::instance().publish(
                    tools3000::core::TranslateSettingsChangedEvent{
                        reloaded.selectionIconEnabled,
                        reloaded.selectionIconBlacklist,
                        reloaded.tripleSpaceTranslateEnabled});
                tools3000::core::MessageBridge::instance().pushEvent("translate:settingsChanged", {
                    {"settings", serialized}
                });
            }
            return {
                {"success", saved},
                {"error", saved ? "" : "failed to persist translation settings"},
                {"settings", serialized}
            };
        });

        mb.registerHandler("translate.openWindow", [](const nlohmann::json& params) -> nlohmann::json {
            const std::string text = params.is_object() ? params.value("text", std::string{}) : std::string{};
            const bool autoTr = params.is_object() ? params.value("autoTranslate", !text.empty()) : false;
            tools3000::core::EventBus::instance().publish(
                tools3000::core::ActionOpenTranslatorEvent{text, autoTr});
            return {{"success", true}};
        });

        mb.registerHandler("translate.multiTranslate", [](const nlohmann::json& params) -> nlohmann::json {
            using namespace tools3000::core::translate;
            if (!params.is_object()) {
                return {{"success", false}, {"error", "invalid request"}};
            }
            const std::string text = params.value("text", std::string{});
            if (text.empty()) {
                return {{"success", false}, {"error", "empty text"}, {"results", nlohmann::json::array()}};
            }
            const std::string sourceLang = params.value("sourceLang", std::string{"auto"});
            const std::string targetLang = params.value("targetLang", std::string{"auto"});
            const std::string promptPreset = params.value("promptPreset", std::string{});
            const bool recordHistory = params.value("recordHistory", true);
            std::vector<std::string> engines;
            if (params.contains("engines") && params["engines"].is_array()) {
                for (const auto& e : params["engines"]) {
                    if (e.is_string()) engines.push_back(e.get<std::string>());
                }
            }
            const auto settings = TranslationService::instance().loadSettings();
            if (engines.empty()) {
                engines = settings.compareEngines;
            }
            const std::string uiLang = tools3000::core::UiI18n::getEffectiveLanguageTag();
            tools3000::core::StatsManager::instance().recordFeatureUsage("use_tr_win");
            const auto multi = TranslationService::instance().translateMultiEngine(
                text, engines, sourceLang, targetLang, uiLang, promptPreset);

            nlohmann::json arr = nlohmann::json::array();
            std::string firstOkText;
            std::string firstOkProvider;
            for (const auto& item : multi.results) {
                if (item.success && firstOkText.empty() && !item.translatedText.empty()) {
                    firstOkText = item.translatedText;
                    firstOkProvider = item.providerId;
                }
                arr.push_back({
                    {"providerId", item.providerId},
                    {"displayName", item.displayName},
                    {"success", item.success},
                    {"text", item.translatedText},
                    {"elapsedMs", item.elapsedMs},
                    {"errorCode", item.errorCode},
                    {"error", item.errorDetail.empty() ? item.errorCode : item.errorDetail}
                });
            }
            if (recordHistory && !firstOkText.empty()) {
                const uint64_t historyId = TranslateVault::instance().addHistory(
                    text, firstOkText,
                    multi.detectedSourceLang.empty() ? sourceLang : multi.detectedSourceLang,
                    multi.effectiveTargetLang.empty() ? targetLang : multi.effectiveTargetLang,
                    firstOkProvider,
                    promptPreset.empty() ? settings.promptPreset : promptPreset);
                if (historyId != 0) {
                    tools3000::core::MessageBridge::instance().pushEvent("translate:historyChanged", {
                        {"action", "add"}, {"id", historyId}
                    });
                }
            }
            return {
                {"success", multi.anySuccess},
                {"detectedSourceLang", multi.detectedSourceLang},
                {"effectiveTargetLang", multi.effectiveTargetLang},
                {"results", arr}
            };
        });

        mb.registerHandler("translate.lookupWord", [](const nlohmann::json& params) -> nlohmann::json {
            using namespace tools3000::core::translate;
            const std::string word = params.is_object() ? params.value("word", std::string{}) : std::string{};
            if (!TranslateDictionary::isLookupEligibleWord(word)) {
                return {{"success", false}, {"isWord", false}, {"word", word}, {"meanings", nlohmann::json::array()}};
            }
            const auto res = TranslateDictionary::lookupWord(word);
            nlohmann::json meaningsJson = nlohmann::json::array();
            for (const auto& m : res.meanings) {
                meaningsJson.push_back({
                    {"pos", m.partOfSpeech},
                    {"definitions", m.definitions},
                    {"examples", m.examples}
                });
            }
            return {
                {"success", res.success},
                {"isWord", res.isWord},
                {"word", res.word},
                {"phoneticUs", res.phoneticUs},
                {"phoneticUk", res.phoneticUk},
                {"audioUs", res.audioUs},
                {"audioUk", res.audioUk},
                {"meanings", meaningsJson},
                {"forms", res.forms},
                {"source", res.source},
                {"error", res.error}
            };
        });

        mb.registerHandler("translate.speakTts", [](const nlohmann::json& params) -> nlohmann::json {
            const std::string text = params.is_object() ? params.value("text", std::string{}) : std::string{};
            const std::string lang = params.is_object() ? params.value("lang", std::string{}) : std::string{};
            const int rate = params.is_object() ? params.value("rate", 0) : 0;
            const bool ok = tools3000::core::translate::TtsPlayer::instance().speakAsync(text, lang, rate);
            return {{"success", ok}};
        });

        mb.registerHandler("translate.stopTts", [](const nlohmann::json&) -> nlohmann::json {
            tools3000::core::translate::TtsPlayer::instance().stop();
            return {{"success", true}};
        });

        mb.registerHandler("translate.getHistory", [](const nlohmann::json& params) -> nlohmann::json {
            const int limit = params.is_object() ? std::clamp(params.value("limit", 50), 1, 200) : 50;
            const auto entries = tools3000::core::translate::TranslateVault::instance().listHistory(limit);
            nlohmann::json items = nlohmann::json::array();
            for (const auto& e : entries) {
                items.push_back({
                    {"id", e.id},
                    {"sourceText", e.sourceText},
                    {"translatedText", e.translatedText},
                    {"sourceLang", e.sourceLang},
                    {"targetLang", e.targetLang},
                    {"providerId", e.providerUsed},
                    {"promptPreset", e.promptPreset},
                    {"timestamp", std::to_string(e.timestampUnix)},
                    {"timestampUnix", e.timestampUnix}
                });
            }
            return {{"success", true}, {"items", items}};
        });

        mb.registerHandler("translate.clearHistory", [](const nlohmann::json&) -> nlohmann::json {
            const bool ok = tools3000::core::translate::TranslateVault::instance().clearHistory();
            if (ok) {
                tools3000::core::MessageBridge::instance().pushEvent("translate:historyChanged", {
                    {"action", "clear"}
                });
            }
            return {{"success", ok}};
        });

        mb.registerHandler("translate.getVocab", [](const nlohmann::json&) -> nlohmann::json {
            const auto entries = tools3000::core::translate::TranslateVault::instance().listVocab();
            nlohmann::json items = nlohmann::json::array();
            for (const auto& v : entries) {
                items.push_back({
                    {"id", v.id},
                    {"word", v.word},
                    {"phonetic", v.phonetic},
                    {"translation", v.translation},
                    {"note", v.note},
                    {"timestamp", std::to_string(v.createdAtUnix)},
                    {"createdAtUnix", v.createdAtUnix}
                });
            }
            return {{"success", true}, {"items", items}};
        });

        mb.registerHandler("translate.toggleVocab", [](const nlohmann::json& params) -> nlohmann::json {
            if (!params.is_object()) {
                return {{"success", false}, {"error", "invalid request"}};
            }
            const std::string word = params.value("word", std::string{});
            const std::string phonetic = params.value("phonetic", std::string{});
            const std::string translation = params.value("translation", std::string{});
            const std::string note = params.value("note", std::string{});
            if (word.empty()) {
                return {{"success", false}, {"error", "word is required"}};
            }
            bool saved = false;
            const bool ok = tools3000::core::translate::TranslateVault::instance().toggleVocab(
                word, phonetic, translation, note, &saved);
            const auto total = tools3000::core::translate::TranslateVault::instance().listVocab().size();
            if (ok) {
                tools3000::core::MessageBridge::instance().pushEvent("translate:vocabChanged", {
                    {"action", saved ? "add" : "remove"}, {"word", word},
                    {"saved", saved}, {"count", static_cast<uint64_t>(total)}
                });
            }
            return {{"success", ok}, {"saved", saved}, {"count", static_cast<uint64_t>(total)}};
        });

        mb.registerHandler("translate.exportVocab", [](const nlohmann::json& params) -> nlohmann::json {
            using namespace tools3000::core::translate;
            const std::string fmt = params.is_object() ? params.value("format", std::string{"csv"}) : std::string{"csv"};
            const bool isAnki = (fmt == "anki" || fmt == "txt");
            const auto entries = TranslateVault::instance().listVocab();
            const std::string payload = isAnki
                ? TranslateVault::formatVocabAsAnkiTsv(entries)
                : TranslateVault::formatVocabAsCsv(entries, true);

            std::wstring targetPathW;
            if (params.is_object() && params.contains("path") && params["path"].is_string() &&
                !params["path"].get_ref<const std::string&>().empty()) {
                targetPathW = tools3000::core::WinUtils::utf8ToWstring(params["path"].get<std::string>());
            } else {
                tools3000::core::FileDialogRequest req;
                req.mode = tools3000::core::FileDialogMode::SaveFile;
                req.title = isAnki
                    ? tools3000::core::trW(L"导出 Anki 生词本", L"Export Vocabulary for Anki")
                    : tools3000::core::trW(L"导出 CSV 生词本", L"Export Vocabulary as CSV");
                req.defaultFileName = isAnki ? L"Tools3000_Vocabulary_Anki.txt" : L"Tools3000_Vocabulary.csv";
                req.defaultExtension = isAnki ? L"txt" : L"csv";
                req.filters = isAnki
                    ? std::vector<tools3000::core::FileDialogFilterSpec>{{L"Anki Text (*.txt)", L"*.txt"}}
                    : std::vector<tools3000::core::FileDialogFilterSpec>{{L"CSV (*.csv)", L"*.csv"}};
                const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
                if (!dlgRes.accepted || dlgRes.selectedPath.empty()) {
                    return {{"success", true}, {"cancelled", true}, {"path", ""}, {"count", static_cast<uint64_t>(entries.size())}};
                }
                targetPathW = dlgRes.selectedPath.wstring();
            }
            const bool wrote = tools3000::core::WinUtils::atomicWriteFileWithFlush(targetPathW, payload);
            return {
                {"success", wrote},
                {"cancelled", false},
                {"path", tools3000::core::WinUtils::wstringToUtf8(targetPathW)},
                {"count", static_cast<uint64_t>(entries.size())},
                {"error", wrote ? "" : "failed to write vocabulary file"}
            };
        });

        mb.registerHandler("ocr.recognizeVlm", [](const nlohmann::json& params) -> nlohmann::json {
            using namespace tools3000::core::translate;
            if (!params.is_object()) {
                return {{"success", false}, {"error", "invalid request"}};
            }
            std::string b64 = params.value("base64Png", std::string{});
            if (b64.empty() && params.contains("imagePath") && params["imagePath"].is_string()) {
                const auto imgPath = std::filesystem::path(
                    tools3000::core::WinUtils::utf8ToWstring(params["imagePath"].get<std::string>()));
                cv::Mat mat;
                if (PinImageContextMenu::loadImageFileAsBgra(imgPath, mat) && !mat.empty()) {
                    std::vector<uint8_t> pngBuf;
                    if (cv::imencode(".png", mat, pngBuf) && !pngBuf.empty()) {
                        b64 = tools3000::core::WinUtils::base64Encode(pngBuf);
                    }
                }
            }
            if (b64.empty()) {
                return {{"success", false}, {"error", "image data is required"}};
            }
            const std::string modeStr = params.value("mode", std::string{"general"});
            VlmOcrMode mode = VlmOcrMode::General;
            if (modeStr == "formula") mode = VlmOcrMode::Formula;
            else if (modeStr == "table") mode = VlmOcrMode::Table;
            else if (modeStr == "handwriting") mode = VlmOcrMode::Handwriting;

            const auto settings = TranslationService::instance().loadSettings();
            const auto res = VlmVisionOcr::recognizePngBase64(b64, settings, mode);
            return {
                {"success", res.success},
                {"text", res.text},
                {"provider", res.providerName},
                {"elapsedMs", res.elapsedMs},
                {"errorCode", res.errorCode},
                {"error", res.errorDetail.empty() ? res.errorCode : res.errorDetail}
            };
        });

        mb.registerHandler("translate.testConnection", [](const nlohmann::json& params) -> nlohmann::json {
            return translate_bridge::handleTestConnection(params);
        });

        auto serializeModelStatus = []() -> nlohmann::json {
            const auto st = tools3000::ocr::DeepOcrEngine::instance().getModelStatus();
            nlohmann::json packsJson = nlohmann::json::array();
            for (const auto& p : st.scriptPacks) {
                packsJson.push_back({
                    {"id", p.id},
                    {"installed", p.installed},
                    {"downloading", p.downloading},
                    {"fileBytes", p.fileBytes},
                    {"estimatedBytes", p.estimatedBytes}
                });
            }
            return {
                {"installed", st.installed},
                {"serverInstalled", st.serverInstalled},
                {"engineGeneration", st.engineGeneration},
                {"upgradeAvailable", st.upgradeAvailable},
                {"downloading", st.downloading},
                {"downloadingServer", st.downloadingServer},
                {"downloadingScriptPack", st.downloadingScriptPack},
                {"progressPercent", st.progressPercent},
                {"downloadedBytes", st.downloadedBytes},
                {"totalBytes", st.totalBytes},
                {"serverTotalBytes", st.serverTotalBytes},
                {"speedBytesPerSec", st.speedBytesPerSec},
                {"activeMirrorHost", st.activeMirrorHost},
                {"mirrorIndex", st.mirrorIndex},
                {"mirrorTotal", st.mirrorTotal},
                {"phase", st.phase},
                {"modelTier", st.modelTier},
                {"activeModelTier", st.activeModelTier},
                {"scriptMode", st.scriptMode},
                {"scriptPacks", std::move(packsJson)},
                {"state", st.state},
                {"currentFile", st.currentFile},
                {"modelDir", st.modelDir},
                {"error", st.error},
                {"safeCpuMode", tools3000::ocr::OcrWorkerClient::instance().isSafeCpuModeLatched()},
                {"safeCpuCooldownRemainingSec", tools3000::ocr::OcrWorkerClient::instance().safeCpuCooldownRemainingSeconds()},
                {"computeBackend", tools3000::ocr::DeepOcrEngine::instance().configuredComputeBackend()},
                {"workerIdleMinutes", tools3000::worker::normalizeOcrWorkerIdleMinutes(tools3000::core::ConfigManager::instance().get<int>("/ocr/workerIdleMinutes", tools3000::worker::Constants::kOcrWorkerIdleMinutesAuto))},
                {"activeBackend", tools3000::ocr::DeepOcrEngine::instance().lastActiveBackendName()},
                {"gpuDemotedByProbe", tools3000::ocr::OcrWorkerClient::instance().isGpuDemotedByProbeCache()},
                {"downloadManifest", tools3000::ocr::DeepOcrEngine::instance().buildOfflineDownloadManifestJson()}
            };
        };

        mb.registerHandler("ocr.testCustomVlm", [](const nlohmann::json& params) -> nlohmann::json {
            using namespace tools3000::core::translate;
            const bool isZh = tools3000::core::isUiLanguageChinese();
            auto trimStr = [](std::string s) -> std::string {
                size_t b = 0;
                while (b < s.size() && std::isspace(static_cast<unsigned char>(s[b]))) ++b;
                size_t e = s.size();
                while (e > b && std::isspace(static_cast<unsigned char>(s[e - 1]))) --e;
                return s.substr(b, e - b);
            };
            auto localizeVlmError = [isZh](const std::string& code, const std::string& detail) -> std::string {
                if (code == "missing_base_url") {
                    return isZh
                        ? "请先填写 OpenAI 兼容接口地址 (Base URL)"
                        : "Please enter an OpenAI-compatible Base URL";
                }
                if (code == "invalid_base_url") {
                    return isZh
                        ? "接口地址格式无效，请填写以 https:// 或 http:// 开头的完整地址"
                        : "Invalid Base URL format; use a valid https:// or http:// URL";
                }
                if (code == "missing_model") {
                    return isZh
                        ? "请先填写多模态识图模型名称 (如 qwen-vl-max / gpt-4o / llava)"
                        : "Please specify a vision model name (e.g. gpt-4o, qwen-vl-max, llava)";
                }
                if (code == "missing_api_key") {
                    return isZh
                        ? "非本机接口需要填写 API Key（或开启复用 AI 翻译凭据）"
                        : "API key is required for non-local endpoints (or enable reusing AI translation credentials)";
                }
                if (code == "vlm_model_required") {
                    return isZh
                        ? "当前端点仅支持纯文本，请配置支持图像输入的多模态模型接口"
                        : "This endpoint is text-only; configure a vision-capable multimodal endpoint";
                }
                if (code == "auth_failed") {
                    return isZh
                        ? "API Key 鉴权失败 (401/403)，请检查密钥或模型访问权限"
                        : "Authentication failed (401/403); verify API key and model permissions";
                }
                if (code == "rate_limited") {
                    return isZh
                        ? "上游接口触发限流 (429)，请稍后重试"
                        : "Upstream API rate-limited (429); please retry shortly";
                }
                if (code == "network") {
                    return std::string(isZh
                        ? "网络连接失败或请求超时，请检查网络、代理与接口地址"
                        : "Network connection failed or timed out; check connectivity, proxy, and endpoint URL") +
                        (detail.empty() ? "" : (" (" + detail + ")"));
                }
                if (code == "http_error") {
                    return std::string(isZh
                        ? "接口返回 HTTP 错误，请确认该模型支持视觉图片输入"
                        : "Endpoint returned an HTTP error; confirm the model supports image input") +
                        (detail.empty() ? "" : (" (" + detail + ")"));
                }
                if (code == "invalid_response" || code == "empty_response") {
                    return isZh
                        ? "模型返回了空内容或无法解析的响应格式"
                        : "Model returned empty or unparseable response content";
                }
                return detail.empty() ? code : (code + ": " + detail);
            };

            CustomVlmConfig cfg = tools3000::ocr::OcrEngine::loadCustomVlmConfig(/*resolveSharedCreds=*/false);
            if (params.is_object()) {
                if (params.contains("baseUrl") && params["baseUrl"].is_string()) {
                    cfg.baseUrl = trimStr(params["baseUrl"].get<std::string>());
                } else if (params.contains("customVlmBaseUrl") && params["customVlmBaseUrl"].is_string()) {
                    cfg.baseUrl = trimStr(params["customVlmBaseUrl"].get<std::string>());
                }
                if (params.contains("model") && params["model"].is_string()) {
                    cfg.model = trimStr(params["model"].get<std::string>());
                } else if (params.contains("customVlmModel") && params["customVlmModel"].is_string()) {
                    cfg.model = trimStr(params["customVlmModel"].get<std::string>());
                }
                if (params.contains("reuseTranslateCreds") && params["reuseTranslateCreds"].is_boolean()) {
                    cfg.reuseTranslateCreds = params["reuseTranslateCreds"].get<bool>();
                } else if (params.contains("customVlmReuseTranslateCreds") && params["customVlmReuseTranslateCreds"].is_boolean()) {
                    cfg.reuseTranslateCreds = params["customVlmReuseTranslateCreds"].get<bool>();
                }
                if (params.contains("timeoutMs") && params["timeoutMs"].is_number_integer()) {
                    cfg.timeoutMs = std::clamp(params["timeoutMs"].get<int>(), 3000, 60000);
                }
                const bool explicitClearKey = params.value("clearApiKey", false) || params.value("clearCustomVlmApiKey", false);
                if (explicitClearKey) {
                    cfg.apiKey.clear();
                } else if (params.contains("apiKey") && params["apiKey"].is_string()) {
                    const std::string suppliedKey = trimStr(params["apiKey"].get<std::string>());
                    if (!suppliedKey.empty()) cfg.apiKey = suppliedKey;
                } else if (params.contains("customVlmApiKey") && params["customVlmApiKey"].is_string()) {
                    const std::string suppliedKey = trimStr(params["customVlmApiKey"].get<std::string>());
                    if (!suppliedKey.empty()) cfg.apiKey = suppliedKey;
                }
            }

            if (cfg.reuseTranslateCreds || (cfg.apiKey.empty() && cfg.baseUrl.empty())) {
                const auto tr = TranslationService::instance().loadSettings();
                if (cfg.baseUrl.empty() && !tr.openaiBaseUrl.empty() &&
                    !TranslationService::isKeylessPublicOpenAiUrl(tr.openaiBaseUrl)) {
                    cfg.baseUrl = tr.openaiBaseUrl;
                }
                if (cfg.apiKey.empty() && !tr.openaiApiKey.empty()) {
                    cfg.apiKey = tr.openaiApiKey;
                }
            }

            std::string precheckCode;
            if (!tools3000::ocr::OcrEngine::isCustomVlmConfigReady(cfg, &precheckCode)) {
                return {
                    {"success", false},
                    {"latencyMs", 0},
                    {"recognizedText", ""},
                    {"lineCount", 0},
                    {"hasBboxes", false},
                    {"model", cfg.model},
                    {"errorCode", precheckCode},
                    {"error", localizeVlmError(precheckCode, "")}
                };
            }

            // 在内存中用 Win32 GDI 渲染清晰的中英双语测试位图，零磁盘读写
            constexpr int kTestW = 520;
            constexpr int kTestH = 160;
            cv::Mat testMat(kTestH, kTestW, CV_8UC3, cv::Scalar(255, 255, 255));
            {
                HDC hdcScreen = GetDC(nullptr);
                HDC hdcMem = hdcScreen ? CreateCompatibleDC(hdcScreen) : nullptr;
                BITMAPINFO bmi{};
                bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
                bmi.bmiHeader.biWidth = kTestW;
                bmi.bmiHeader.biHeight = -kTestH;
                bmi.bmiHeader.biPlanes = 1;
                bmi.bmiHeader.biBitCount = 32;
                bmi.bmiHeader.biCompression = BI_RGB;
                void* bits = nullptr;
                HBITMAP hDib = hdcMem ? CreateDIBSection(hdcMem, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0) : nullptr;
                if (hdcMem && hDib && bits) {
                    HGDIOBJ oldBmp = SelectObject(hdcMem, hDib);
                    RECT fullRc{0, 0, kTestW, kTestH};
                    HBRUSH whiteBrush = CreateSolidBrush(RGB(255, 255, 255));
                    FillRect(hdcMem, &fullRc, whiteBrush);
                    DeleteObject(whiteBrush);

                    SetBkMode(hdcMem, TRANSPARENT);
                    SetTextColor(hdcMem, RGB(20, 24, 31));
                    HFONT hFont = CreateFontW(
                        -34, 0, 0, 0, FW_SEMIBOLD, FALSE, FALSE, FALSE,
                        DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
                        CLEARTYPE_QUALITY, DEFAULT_PITCH | FF_SWISS, L"Microsoft YaHei UI");
                    HGDIOBJ oldFont = hFont ? SelectObject(hdcMem, hFont) : nullptr;

                    RECT line1Rc{24, 24, kTestW - 24, 78};
                    RECT line2Rc{24, 86, kTestW - 24, 140};
                    DrawTextW(hdcMem, L"Tools3000 OCR Test", -1, &line1Rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
                    DrawTextW(hdcMem, L"视觉识图测试 2026", -1, &line2Rc, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

                    if (oldFont) SelectObject(hdcMem, oldFont);
                    if (hFont) DeleteObject(hFont);
                    GdiFlush();

                    cv::Mat bgra(kTestH, kTestW, CV_8UC4, bits);
                    cv::cvtColor(bgra, testMat, cv::COLOR_BGRA2BGR);

                    SelectObject(hdcMem, oldBmp);
                    DeleteObject(hDib);
                }
                if (hdcMem) DeleteDC(hdcMem);
                if (hdcScreen) ReleaseDC(nullptr, hdcScreen);
            }

            const auto res = tools3000::ocr::OcrEngine::recognizeWithCustomVlm(testMat, cfg);
            return {
                {"success", res.success},
                {"latencyMs", res.elapsedMs},
                {"recognizedText", res.rawText},
                {"lineCount", static_cast<int>(res.lines.size())},
                {"hasBboxes", res.hasBboxes},
                {"model", res.modelUsed.empty() ? cfg.model : res.modelUsed},
                {"errorCode", res.errorCode},
                {"error", res.success ? "" : localizeVlmError(res.errorCode, res.errorDetail)}
            };
        });

        mb.registerHandler("ocr.getStatus", [serializeModelStatus](const nlohmann::json&) -> nlohmann::json {
            const auto& ocr = tools3000::ocr::OcrEngine::instance();
            const bool deepInstalled = tools3000::ocr::DeepOcrEngine::instance().isModelInstalled();
            const auto customVlm = tools3000::ocr::OcrEngine::loadCustomVlmConfig(/*resolveSharedCreds=*/true);
            const bool customVlmReady = customVlm.enabled &&
                                        tools3000::ocr::OcrEngine::isCustomVlmConfigReady(customVlm);
            const std::string engPref = tools3000::core::ConfigManager::instance().get<std::string>("/ocr/engine", "auto");
            const std::string effectiveEngine = customVlmReady
                ? "custom_vlm"
                : (((engPref == "auto" || engPref == "ppocr_v4") && deepInstalled)
                    ? "ppocr_v4"
                    : "windows");
            return {
                {"available", ocr.isAvailable()},
                {"windowsOcrAvailable", ocr.isWindowsOcrAvailable()},
                {"deepOcrInstalled", deepInstalled},
                {"customVlmEnabled", customVlm.enabled},
                {"customVlmConfigured", customVlmReady},
                {"customVlmModel", customVlm.model},
                {"effectiveEngine", effectiveEngine},
                {"modelStatus", serializeModelStatus()}
            };
        });

        mb.registerHandler("ocr.getModelStatus", [serializeModelStatus](const nlohmann::json&) -> nlohmann::json {
            return serializeModelStatus();
        });

        mb.registerHandler("ocr.downloadModel", [serializeModelStatus](const nlohmann::json& params) -> nlohmann::json {
            std::string tier = "mobile";
            if (params.is_object() && params.contains("tier") && params["tier"].is_string()) {
                const std::string reqTier = params["tier"].get<std::string>();
                if (reqTier == "server") {
                    tier = "server";
                }
            }
            const bool started = tools3000::ocr::DeepOcrEngine::instance().startModelDownload(tier);
            return {
                {"success", started},
                {"modelStatus", serializeModelStatus()}
            };
        });

        mb.registerHandler("ocr.cancelModelDownload", [serializeModelStatus](const nlohmann::json&) -> nlohmann::json {
            tools3000::ocr::DeepOcrEngine::instance().cancelModelDownload();
            return {
                {"success", true},
                {"modelStatus", serializeModelStatus()}
            };
        });

        mb.registerHandler("ocr.deleteServerModel", [serializeModelStatus](const nlohmann::json&) -> nlohmann::json {
            const bool deleted = tools3000::ocr::DeepOcrEngine::instance().deleteServerModel();
            return {
                {"success", deleted},
                {"modelStatus", serializeModelStatus()}
            };
        });

        mb.registerHandler("ocr.downloadScriptPack", [serializeModelStatus](const nlohmann::json& params) -> nlohmann::json {
            std::string packId;
            if (params.is_object() && params.contains("packId") && params["packId"].is_string()) {
                packId = params["packId"].get<std::string>();
            }
            const bool started = !packId.empty() &&
                                 tools3000::ocr::DeepOcrEngine::instance().startScriptPackDownload(packId);
            return {
                {"success", started},
                {"modelStatus", serializeModelStatus()}
            };
        });

        mb.registerHandler("ocr.deleteScriptPack", [serializeModelStatus](const nlohmann::json& params) -> nlohmann::json {
            std::string packId;
            if (params.is_object() && params.contains("packId") && params["packId"].is_string()) {
                packId = params["packId"].get<std::string>();
            }
            const bool deleted = !packId.empty() &&
                                 tools3000::ocr::DeepOcrEngine::instance().deleteScriptPack(packId);
            return {
                {"success", deleted},
                {"modelStatus", serializeModelStatus()}
            };
        });

        mb.registerHandler("ocr.importOfflinePack", [serializeModelStatus](const nlohmann::json& params) -> nlohmann::json {
            std::vector<std::wstring> inputPaths = extractPathsFromImportParams(params);
            const bool pickFolder = params.is_object() && params.value("pickFolder", false);
            if (inputPaths.empty()) {
                const bool isZh = tools3000::core::isUiLanguageChinese();
                const std::wstring dlgTitle = pickFolder
                    ? tools3000::core::trWCstrFor(isZh, L"选择包含离线 OCR 模型的文件夹", L"Select folder containing offline OCR models")
                    : tools3000::core::trWCstrFor(isZh, L"选择离线 OCR 模型文件 (.onnx / .zip)", L"Select offline OCR model files (.onnx / .zip)");
                inputPaths = pickOfflineModelPathsViaDialog(pickFolder, dlgTitle, /*allowMultiSelect=*/true);
                if (inputPaths.empty()) {
                    const auto stJson = serializeModelStatus();
                    return {
                        {"success", false},
                        {"cancelled", true},
                        {"importedCount", 0},
                        {"importedFiles", nlohmann::json::array()},
                        {"summary", ""},
                        {"status", stJson},
                        {"modelStatus", stJson},
                        {"error", ""}
                    };
                }
            }
            std::string summary;
            std::string err;
            std::vector<std::string> importedFiles;
            const bool ok = tools3000::ocr::DeepOcrEngine::instance().importOfflineFiles(
                inputPaths, summary, err, &importedFiles);
            const auto stJson = serializeModelStatus();
            return {
                {"success", ok},
                {"cancelled", false},
                {"importedCount", static_cast<int>(importedFiles.size())},
                {"importedFiles", importedFiles},
                {"summary", summary},
                {"status", stJson},
                {"modelStatus", stJson},
                {"error", err}
            };
        });

        mb.registerHandler("ocr.rescanModels", [serializeModelStatus](const nlohmann::json&) -> nlohmann::json {
            tools3000::ocr::DeepOcrEngine::instance().rescanModels();
            const auto stJson = serializeModelStatus();
            return {
                {"success", true},
                {"status", stJson},
                {"modelStatus", stJson}
            };
        });

        mb.registerHandler("ocr.resetSafeCpuMode", [serializeModelStatus](const nlohmann::json&) -> nlohmann::json {
            tools3000::ocr::OcrWorkerClient::instance().resetSafeCpuMode();
            tools3000::ocr::DeepOcrEngine::instance().resetGpuRuntimeBlacklist();
            const auto stJson = serializeModelStatus();
            return {
                {"success", true},
                {"status", stJson},
                {"modelStatus", stJson}
            };
        });

        auto serializeInpaintStatus = []() -> nlohmann::json {
            const auto st = tools3000::capture::AiInpaintEngine::instance().getModelStatus();
            return {
                {"installed", st.installed},
                {"downloading", st.downloading},
                {"progressPercent", st.progressPercent},
                {"downloadedBytes", st.downloadedBytes},
                {"totalBytes", st.totalBytes},
                {"speedBytesPerSec", st.speedBytesPerSec},
                {"activeMirrorHost", st.activeMirrorHost},
                {"mirrorIndex", st.mirrorIndex},
                {"mirrorTotal", st.mirrorTotal},
                {"phase", st.phase},
                {"state", st.state},
                {"modelDir", st.modelDir},
                {"modelFile", st.modelFile},
                {"error", st.error},
                {"usingGpu", st.usingGpu},
                {"downloadManifest", tools3000::capture::AiInpaintEngine::instance().buildOfflineDownloadManifestJson()}
            };
        };

        mb.registerHandler("capture.getInpaintModelStatus", [serializeInpaintStatus](const nlohmann::json&) -> nlohmann::json {
            return serializeInpaintStatus();
        });

        mb.registerHandler("capture.getAiInpaintStatus", [serializeInpaintStatus](const nlohmann::json&) -> nlohmann::json {
            return serializeInpaintStatus();
        });

        mb.registerHandler("capture.importAiInpaintModel", [serializeInpaintStatus](const nlohmann::json& params) -> nlohmann::json {
            std::vector<std::wstring> inputPaths = extractPathsFromImportParams(params);
            const bool pickFolder = params.is_object() && params.value("pickFolder", false);
            if (inputPaths.empty()) {
                const bool isZh = tools3000::core::isUiLanguageChinese();
                const std::wstring dlgTitle = pickFolder
                    ? tools3000::core::trWCstrFor(isZh, L"选择包含 AI 擦除模型的文件夹", L"Select folder containing AI inpaint model")
                    : tools3000::core::trWCstrFor(isZh, L"选择 MI-GAN 512 AI 擦除模型 (.onnx / .zip)", L"Select MI-GAN 512 AI inpaint model (.onnx / .zip)");
                inputPaths = pickOfflineModelPathsViaDialog(pickFolder, dlgTitle, /*allowMultiSelect=*/false);
                if (inputPaths.empty()) {
                    const auto stJson = serializeInpaintStatus();
                    return {
                        {"success", false},
                        {"cancelled", true},
                        {"status", stJson},
                        {"modelStatus", stJson},
                        {"error", ""}
                    };
                }
            }
            std::string err;
            const bool ok = tools3000::capture::AiInpaintEngine::instance().importOfflineFiles(inputPaths, err);
            const auto stJson = serializeInpaintStatus();
            return {
                {"success", ok},
                {"cancelled", false},
                {"status", stJson},
                {"modelStatus", stJson},
                {"error", err}
            };
        });

        mb.registerHandler("capture.rescanAiInpaintModel", [serializeInpaintStatus](const nlohmann::json&) -> nlohmann::json {
            tools3000::capture::AiInpaintEngine::instance().rescanModel();
            const auto stJson = serializeInpaintStatus();
            return {
                {"success", true},
                {"status", stJson},
                {"modelStatus", stJson}
            };
        });

        mb.registerHandler("capture.downloadInpaintModel", [serializeInpaintStatus](const nlohmann::json&) -> nlohmann::json {
            const bool started = tools3000::capture::AiInpaintEngine::instance().startModelDownload();
            return {
                {"success", started},
                {"modelStatus", serializeInpaintStatus()}
            };
        });

        mb.registerHandler("capture.cancelInpaintModelDownload", [serializeInpaintStatus](const nlohmann::json&) -> nlohmann::json {
            tools3000::capture::AiInpaintEngine::instance().cancelModelDownload();
            return {
                {"success", true},
                {"modelStatus", serializeInpaintStatus()}
            };
        });

        mb.registerHandler("capture.deleteInpaintModel", [serializeInpaintStatus](const nlohmann::json&) -> nlohmann::json {
            const bool deleted = tools3000::capture::AiInpaintEngine::instance().deleteModel();
            return {
                {"success", deleted},
                {"modelStatus", serializeInpaintStatus()}
            };
        });

        mb.registerHandler("ocr.recognizeImageFile", [](const nlohmann::json& params) -> nlohmann::json {
            std::string path = params.value("path", "");
            if (path.empty()) return {{"success", false}, {"error", "path is required"}};
            const auto page = tools3000::ocr::OcrEngine::instance().recognizeImageFilePage(path);
            std::string text;
            const tools3000::ocr::OcrResult* prevLine = nullptr;
            for (const auto& r : page.lines) {
                if (r.text.empty()) continue;
                if (!text.empty() && prevLine != nullptr) {
                    if (!tools3000::ocr::OcrEngine::shouldSeamlessJoinSoftWrappedJsonLine(
                            text, r.text, &prevLine->box, &r.box)) {
                        text += '\n';
                    }
                }
                text += r.text;
                prevLine = &r;
            }
            const auto& ocrCfg = tools3000::core::ConfigManager::instance();
            bool copy = params.value("copyToClipboard", ocrCfg.get<bool>("/ocr/copyResult", true));
            const std::string lineBreakMode = (params.contains("lineBreakMode") && params["lineBreakMode"].is_string())
                ? tools3000::ocr::OcrEngine::normalizeLineBreakMode(params["lineBreakMode"].get<std::string>())
                : loadOcrLineBreakMode(ocrCfg);
            const std::string formattedText =
                tools3000::ocr::formatOcrTextForClipboardWithSource(
                    text, tools3000::ocr::OcrTextSource::Body, lineBreakMode, &page.lines);
            if (copy && !formattedText.empty()) tools3000::core::WinUtils::copyToClipboard(formattedText);
            return {
                {"success", true},
                {"text", formattedText},
                {"copied", copy && !formattedText.empty()},
                {"activeEngine", page.activeEngine},
                {"usedCustomVlm", page.usedCustomVlm},
                {"customVlmAttempted", page.customVlmAttempted},
                {"hasBboxes", page.customVlmHasBboxes},
                {"fallbackReason", page.fallbackReason},
                {"lineCount", static_cast<int>(page.lines.size())},
                {"elapsedMs", page.elapsedMs}
            };
        });

        mb.registerHandler("ocr.openResultWindow", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            const std::string text = params.value("text", "");
            bool hasAnchor = false;
            RECT anchorRc{};
            if (params.contains("anchorRect") && params["anchorRect"].is_object()) {
                const auto& ar = params["anchorRect"];
                anchorRc.left = ar.value("left", 0);
                anchorRc.top = ar.value("top", 0);
                anchorRc.right = ar.value("right", 0);
                anchorRc.bottom = ar.value("bottom", 0);
                hasAnchor = (anchorRc.right > anchorRc.left && anchorRc.bottom > anchorRc.top);
            }
            return callOnUiThread([text, hasAnchor, anchorRc]() -> nlohmann::json {
                auto& win = tools3000::ocr::OcrResultWindow::instance();
                win.showResult(text, hasAnchor ? &anchorRc : nullptr);
                RECT rc{};
                RECT winRc{};
                if (win.hwnd()) {
                    GetClientRect(win.hwnd(), &rc);
                    GetWindowRect(win.hwnd(), &winRc);
                }
                const float cw = static_cast<float>((std::max)(1L, rc.right - rc.left));
                return {
                    {"success", win.hwnd() != nullptr && IsWindow(win.hwnd())},
                    {"lineCount", static_cast<int>(win.lineCount())},
                    {"maxScroll", win.maxScroll()},
                    {"singleLineFooter", win.isFooterHintSingleLine(cw)},
                    {"windowLeft", static_cast<int>(winRc.left)},
                    {"windowTop", static_cast<int>(winRc.top)},
                    {"windowRight", static_cast<int>(winRc.right)},
                    {"windowBottom", static_cast<int>(winRc.bottom)}
                };
            });
        });

        mb.registerHandler("ocr.selectResultRange", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            return callOnUiThread([params]() -> nlohmann::json {
                auto& win = tools3000::ocr::OcrResultWindow::instance();
                if (params.contains("setMergeParagraphs") && params["setMergeParagraphs"].is_boolean()) {
                    win.setMergeParagraphs(params["setMergeParagraphs"].get<bool>());
                }
                if (params.value("clear", false)) {
                    win.clearSelection();
                } else if (params.value("selectAll", false)) {
                    win.selectAll();
                } else if (params.contains("anchorLine") && params.contains("activeLine")) {
                    tools3000::ocr::OcrResultWindow::TextPosition anchor{
                        params.value("anchorLine", 0),
                        static_cast<UINT32>((std::max)(0, params.value("anchorOffset", 0)))
                    };
                    tools3000::ocr::OcrResultWindow::TextPosition caret{
                        params.value("activeLine", 0),
                        static_cast<UINT32>((std::max)(0, params.value("activeOffset", 0)))
                    };
                    win.setSelectionRange(anchor, caret);
                }
                std::string copiedWord;
                if (params.contains("selectWordLine") && params.contains("selectWordOffset")) {
                    copiedWord = win.selectAndCopyWordAt({
                        params.value("selectWordLine", 0),
                        static_cast<UINT32>((std::max)(0, params.value("selectWordOffset", 0)))
                    });
                }
                if (params.contains("insertText") && params["insertText"].is_string()) {
                    win.insertTextAtCaret(
                        tools3000::core::WinUtils::utf8ToWstring(params["insertText"].get<std::string>()));
                }
                if (params.value("deleteBackward", false)) {
                    win.deleteBackwardAtCaret();
                }
                if (params.value("copy", false)) {
                    win.copySelectionOrAll();
                }
                RECT rc{};
                if (win.hwnd()) GetClientRect(win.hwnd(), &rc);
                const float cw = static_cast<float>((std::max)(1L, rc.right - rc.left));
                return {
                    {"success", true},
                    {"lineCount", static_cast<int>(win.lineCount())},
                    {"mergeParagraphs", win.isMergeParagraphsEnabled()},
                    {"currentText", win.currentTextUtf8()},
                    {"copiedWord", copiedWord},
                    {"hasSelection", win.hasSelection()},
                    {"selectedText", win.selectedTextUtf8()},
                    {"scrollY", win.scrollY()},
                    {"maxScroll", win.maxScroll()},
                    {"singleLineFooter", win.isFooterHintSingleLine(cw)}
                };
            });
        });

        mb.registerHandler("ocr.closeResultWindow", [callOnUiThread](const nlohmann::json&) -> nlohmann::json {
            return callOnUiThread([]() -> nlohmann::json {
                tools3000::ocr::OcrResultWindow::instance().cleanup();
                return {{"success", true}};
            });
        });

        mb.registerHandler("capture.pinImageFile", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            std::string path = params.value("path", "");
            const bool autoOcr = params.value("autoOcr", false);
            const bool autoTranslate = params.value("autoTranslate", false);
            if (path.empty()) return {{"success", false}, {"error", "path is required"}};
            try {
                const auto filePath = std::filesystem::path(tools3000::core::WinUtils::utf8ToWstring(path));
                if (!std::filesystem::exists(filePath)) return {{"success", false}, {"error", "file not found"}};
                cv::Mat image;
                if (PinImageContextMenu::loadImageFileAsBgra(filePath, image) && !image.empty()) {
                    return callOnUiThread([img = std::move(image), autoOcr, autoTranslate]() -> nlohmann::json {
                        const auto pin = tools3000::capture::PinWindow::createWithAutoFit(img, tools3000::capture::PinSpawnOrigin::ImageFile);
                        if (pin) {
                            if (autoTranslate) {
                                pin->translateInPlace(false, false);
                            } else if (autoOcr) {
                                pin->extractText();
                            }
                        }
                        return {{"success", static_cast<bool>(pin)}};
                    });
                }
            } catch (const std::exception& e) {
                LOG_ERROR("贴图文件加载失败: {}", e.what());
                return {{"success", false}, {"error", e.what()}};
            }
            return {{"success", false}, {"error", "unsupported or invalid image"}};
        });

        m_pinTextSubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::ActionPinTextEvent>(
            [](const tools3000::core::ActionPinTextEvent& ev) {
                if (ev.text.empty()) return;
                const std::wstring textW = tools3000::core::WinUtils::utf8ToWstring(ev.text);
                if (textW.empty()) return;
                auto runPin = [textW, clipId = ev.clipboardItemId, hash = ev.imageHash, note = ev.initialNoteUtf8, keepFocus = ev.preserveCallerFocus, avoid = ev.avoidRect]() {
                    const int slot = keepFocus ? tools3000::capture::clipboardPinCascadeTracker().nextSlot(GetTickCount64()) : -1;
                    auto pin = tools3000::capture::PinWindow::createFromText(textW, keepFocus ? &avoid : nullptr, slot, !keepFocus);
                    if (!pin) {
                        const bool isZh = tools3000::core::isUiLanguageChinese();
                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                            tools3000::core::trWCstrFor(
                                isZh,
                                L"当前文本为空，无法生成桌面贴图",
                                L"Text is empty and cannot be pinned to screen")});
                    } else if (clipId > 0 || !hash.empty() || !note.empty()) {
                        pin->setNoteOrigin(clipId, hash, note, /*broadcastSync=*/false);
                    }
                };
                auto& disp = tools3000::core::MainThreadDispatcher::instance();
                if (disp.isInitialized()) {
                    disp.post(std::move(runPin));
                } else {
                    runPin();
                }
            });

        m_pinImageFileSubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::ActionPinImageFileEvent>(
            [](const tools3000::core::ActionPinImageFileEvent& ev) {
                if (ev.path.empty()) return;
                std::thread([path = ev.path, autoOcr = ev.autoOcr, autoTranslate = ev.autoTranslate,
                             openOcrWorkbench = ev.openOcrWorkbench, keepFocus = ev.preserveCallerFocus, avoid = ev.avoidRect,
                             clipId = ev.clipboardItemId, hash = ev.imageHash, note = ev.initialNoteUtf8]() {
                    try {
                        const auto filePath = std::filesystem::path(tools3000::core::WinUtils::utf8ToWstring(path));
                        cv::Mat image;
                        if (!PinImageContextMenu::loadImageFileAsBgra(filePath, image) || image.empty()) {
                            const bool isZh = tools3000::core::isUiLanguageChinese();
                            tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                                tools3000::core::trWCstrFor(isZh, L"无法贴图该图片文件，请检查格式或文件是否存在", L"Unable to pin image file; check format or path")});
                            return;
                        }
                        if (openOcrWorkbench) {
                            const uint64_t loadingSessionToken =
                                tools3000::ocr::OcrResultWindow::instance().beginLoadingSession();
                            tools3000::core::MainThreadDispatcher::instance().post(
                                [imgPreview = image.clone(), loadingSessionToken]() {
                                    if (!tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                                        return;
                                    }
                                    const bool zh = tools3000::core::isUiLanguageChinese();
                                    tools3000::ocr::OcrResultWindow::instance().showWorkbenchLoading(
                                        imgPreview, nullptr,
                                        tools3000::core::trWCstrFor(zh, L"识别中", L"Recognizing"));
                                });
                            auto page = tools3000::ocr::OcrEngine::instance().extractPage(image);
                            if (page.customVlmAttempted && !page.usedCustomVlm && !page.fallbackReason.empty()) {
                                const bool zhNotify = isEffectiveUiChinese();
                                const bool fellBackLocal = (page.activeEngine != "custom_vlm");
                                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                                    fellBackLocal
                                        ? std::wstring(zhNotify
                                            ? L"自定义多模态识图不可用，已自动回退本地 OCR"
                                            : L"Custom VLM OCR unavailable; automatically fell back to local OCR")
                                        : std::wstring(zhNotify
                                            ? L"自定义多模态识图失败，请检查模型地址与密钥配置"
                                            : L"Custom VLM OCR failed; please check endpoint URL and API key")
                                });
                            }
                            auto fullText = tools3000::ocr::collectOcrPageText(page.lines, page.qrCodes);
                            const auto& ocrCfg = tools3000::core::ConfigManager::instance();
                            const bool copy = ocrCfg.get<bool>("/ocr/copyResult", true);
                            if (copy && tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                                tools3000::ocr::copyOcrTextToClipboard(fullText.text, fullText.source, &page.lines);
                            }
                            const bool zhNow = isEffectiveUiChinese();
                            std::wstring badge;
                            std::wstring detail;
                            tools3000::ocr::OcrEngine::formatEngineProvenance(
                                page.engineSources, page.elapsedMs, zhNow, badge, detail);
                            tools3000::core::MainThreadDispatcher::instance().post(
                                [img = std::move(image), page = std::move(page), fullText = std::move(fullText),
                                 loadingSessionToken, badge = std::move(badge), detail = std::move(detail)]() mutable {
                                    if (!tools3000::ocr::OcrResultWindow::instance().isLoadingSessionActive(loadingSessionToken)) {
                                        LOG_INFO("PluginEntry: skipped late file-OCR workbench popup because loading window was dismissed (token={})",
                                                 loadingSessionToken);
                                        return;
                                    }
                                    auto payload = buildOcrWorkbenchPayload(
                                        img, std::move(page), std::move(fullText),
                                        std::move(badge), std::move(detail));
                                    tools3000::ocr::OcrResultWindow::instance().showWorkbenchResult(payload, nullptr);
                                });
                            return;
                        }
                        tools3000::core::MainThreadDispatcher::instance().post(
                            [img = std::move(image), autoOcr, autoTranslate, clipId, hash, note, keepFocus, avoid]() {
                                const int slot = keepFocus ? tools3000::capture::clipboardPinCascadeTracker().nextSlot(GetTickCount64()) : -1;
                                const auto pin = tools3000::capture::PinWindow::createWithAutoFit(img, tools3000::capture::PinSpawnOrigin::ImageFile, nullptr, nullptr, 0, 0, keepFocus ? &avoid : nullptr, slot, !keepFocus);
                                if (pin) {
                                    if (clipId > 0 || !hash.empty() || !note.empty()) {
                                        pin->setNoteOrigin(clipId, hash, note, /*broadcastSync=*/false);
                                    }
                                    if (autoTranslate) {
                                        pin->translateInPlace(false, false);
                                    } else if (autoOcr) {
                                        pin->extractText();
                                    }
                                }
                            });
                    } catch (...) {
                    }
                }).detach();
            });

        m_imageNoteSyncSubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::ImageNoteSyncEvent>(
            [](const tools3000::core::ImageNoteSyncEvent& ev) {
                if (ev.origin != "clipboard") return;
                tools3000::core::MainThreadDispatcher::instance().post(
                    [clipId = ev.clipboardItemId, hash = ev.imageHash, note = ev.noteUtf8]() {
                        tools3000::capture::PinWindow::applySyncedNoteFromClipboard(clipId, hash, note);
                    });
            });

        mb.registerHandler("capture.copyHistoryItem", [](const nlohmann::json& params) -> nlohmann::json {
            const uint64_t id = params.value("id", static_cast<uint64_t>(0));
            const int index = params.value("index", -1);
            const std::string fallbackPath = params.value("path", "");
            cv::Mat image;
            std::string resolvedPath;
            CaptureRegion region{};
            if (!loadHistoryImageAndMeta(id, index, fallbackPath, image, resolvedPath, region)) {
                return {{"success", false}, {"error", "history image not available"}};
            }
            const std::wstring widePath = tools3000::core::WinUtils::utf8ToWstring(resolvedPath);
            const CaptureRegion* pReg = (region.width > 0 && region.height > 0) ? &region : nullptr;
            const bool copied = ClipboardUtils::copyImageToClipboard(image, widePath, nullptr, pReg);
            return {{"success", copied}, {"error", copied ? "" : "failed to copy image to clipboard"}};
        });

        mb.registerHandler("capture.saveHistoryItemAs", [](const nlohmann::json& params) -> nlohmann::json {
            const uint64_t id = params.value("id", static_cast<uint64_t>(0));
            const int index = params.value("index", -1);
            const std::string fallbackPath = params.value("path", "");
            const std::string directTarget = params.value("targetPath", "");
            cv::Mat image;
            std::string resolvedPath;
            CaptureRegion region{};
            if (!loadHistoryImageAndMeta(id, index, fallbackPath, image, resolvedPath, region)) {
                return {{"success", false}, {"error", "history image not available"}};
            }
            const int quality = std::clamp(
                tools3000::core::ConfigManager::instance().get<int>("/capture/quality", 90), 1, 100);

            if (!directTarget.empty()) {
                std::filesystem::path target(tools3000::core::WinUtils::utf8ToWstring(directTarget));
                if (!target.has_extension()) target += L".png";
                const bool ok = encodeAndWriteImageFile(image, target, quality);
                return {
                    {"success", ok},
                    {"saved", ok},
                    {"path", ok ? tools3000::core::WinUtils::wstringToUtf8(target.wstring()) : ""},
                    {"error", ok ? "" : "failed to write image file"}
                };
            }

            auto& cfg = tools3000::core::ConfigManager::instance();
            const auto histEntry = (id > 0) ? CaptureHistory::instance().getById(id)
                                            : ((index >= 0) ? CaptureHistory::instance().get(index) : std::nullopt);
            std::wstring defaultFileName = tools3000::core::WinUtils::utf8ToWstring(
                tools3000::capture::formatConfiguredSaveAsFilenameNow(
                    cfg, "Tools3000", "png",
                    histEntry ? std::string_view(histEntry->sourceApp) : std::string_view{},
                    histEntry ? std::string_view(histEntry->windowTitle) : std::string_view{},
                    image.cols, image.rows));
            if (!resolvedPath.empty()) {
                const std::filesystem::path src(tools3000::core::WinUtils::utf8ToWstring(resolvedPath));
                if (!src.filename().empty()) defaultFileName = src.filename().wstring();
            }

            tools3000::core::FileDialogRequest req;
            req.mode = tools3000::core::FileDialogMode::SaveFile;
            req.ownerHwnd = GetForegroundWindow();
            req.defaultExtension = L"png";
            req.defaultFileName = defaultFileName;
            req.initialDirectory = resolveConfiguredCaptureSaveDirectory();
            req.initialFilterIndex = 1;
            req.filters = {{L"PNG Image (*.png)", L"*.png"}, {L"JPEG Image (*.jpg;*.jpeg)", L"*.jpg;*.jpeg"},
                           {L"WebP Image (*.webp)", L"*.webp"}, {L"Bitmap (*.bmp)", L"*.bmp"}};
            const auto dlgRes = tools3000::core::OutOfProcessFileDialog::show(req);
            if (!dlgRes.accepted || dlgRes.selectedPath.empty()) return {{"success", true}, {"saved", false}, {"cancelled", true}};
            std::filesystem::path chosenPath = dlgRes.selectedPath;
            const UINT chosenTypeIndex = dlgRes.selectedFilterIndex;
            if (!chosenPath.has_extension()) {
                chosenPath += (chosenTypeIndex == 2) ? L".jpg" : (chosenTypeIndex == 3) ? L".webp" : (chosenTypeIndex == 4) ? L".bmp" : L".png";
            }
            const bool ok = encodeAndWriteImageFile(image, chosenPath, quality);
            const std::string savedUtf8 = ok ? tools3000::core::WinUtils::wstringToUtf8(chosenPath.wstring()) : "";
            return {{"success", ok}, {"saved", ok}, {"path", savedUtf8}, {"error", ok ? "" : "failed to save image"}};
        });

        mb.registerHandler("capture.pasteAsPin", [callOnUiThread](const nlohmann::json&) -> nlohmann::json {
            return callOnUiThread([]() -> nlohmann::json {
                auto pin = tools3000::capture::PinWindow::pasteNextHistoryOrClipboard();
                return {{"success", static_cast<bool>(pin)}};
            });
        });

        mb.registerHandler("capture.inspectScrollControlBar", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            return callOnUiThread([params]() -> nlohmann::json {
                const float scale = params.value("scale", 1.0f);
                const bool chinese = params.value("chinese", true);
                const bool paused = params.value("paused", false);
                const auto snap = ScrollCaptureOverlay::instance().computeControlBarLayoutForTest(scale, chinese, paused);
                nlohmann::json buttons = nlohmann::json::array();
                for (size_t i = 0; i < snap.buttonRects.size(); ++i) {
                    buttons.push_back({
                        {"left", snap.buttonRects[i].left},
                        {"top", snap.buttonRects[i].top},
                        {"right", snap.buttonRects[i].right},
                        {"bottom", snap.buttonRects[i].bottom},
                        {"keycap", tools3000::core::WinUtils::wstringToUtf8(snap.keycaps[i])}
                    });
                }
                return {
                    {"success", true},
                    {"barWidth", snap.barWidth},
                    {"barHeight", snap.barHeight},
                    {"dividerX", snap.dividerX},
                    {"buttons", buttons}
                };
            });
        });

        mb.registerHandler("capture.inspectPinNoteState", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            return callOnUiThread([params]() -> nlohmann::json {
                auto pin = tools3000::capture::PinWindow::latestInstance();
                if (!pin || !pin->isAlive()) {
                    return {{"success", false}, {"error", "no active pin window"}};
                }
                if (params.value("openEditor", false)) {
                    pin->openNoteEditor();
                }
                if (params.contains("closeCommit") && params["closeCommit"].is_boolean()) {
                    PinNotePopup::instance().close(params["closeCommit"].get<bool>());
                }
                HWND popHwnd = PinNotePopup::instance().popupHwnd();
                HWND editHwnd = PinNotePopup::instance().editHwnd();
                HWND fgHwnd = GetForegroundWindow();
                HWND focusHwnd = GetFocus();
                HWND barHwnd = FindWindowW(L"Tools3000_PinFloatingBarWindow", nullptr);
                const bool barVisible = (barHwnd != nullptr && IsWindowVisible(barHwnd) != FALSE);
                return {
                    {"success", true},
                    {"note", pin->noteUtf8()},
                    {"popupOpen", PinNotePopup::instance().isOpen()},
                    {"popupHwnd", reinterpret_cast<std::uintptr_t>(popHwnd)},
                    {"editHwnd", reinterpret_cast<std::uintptr_t>(editHwnd)},
                    {"fgHwnd", reinterpret_cast<std::uintptr_t>(fgHwnd)},
                    {"focusHwnd", reinterpret_cast<std::uintptr_t>(focusHwnd)},
                    {"floatingBarVisible", barVisible}
                };
            });
        });

        mb.registerHandler("capture.scrollCaptureE2eControl", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            return callOnUiThread([params]() -> nlohmann::json {
                const std::string action = params.value("action", std::string{"state"});
                auto& sc = ScrollCapture::instance();
                auto parseMode = [](const std::string& s) {
                    if (s == "manual") return ScrollMode::Manual;
                    if (s == "horizontal") return ScrollMode::Horizontal;
                    if (s == "freepan") return ScrollMode::FreePan;
                    return ScrollMode::Auto;
                };
                if (action == "start") {
                    RECT rc{params.value("left", 100), params.value("top", 100), params.value("right", 500), params.value("bottom", 400)};
                    ScrollCaptureOptions opts{};
                    opts.captureRect = rc; opts.mode = parseMode(params.value("mode", std::string{"auto"}));
                    opts.interactiveHoldAtBottom = true;
                    opts.isUiHotZone = [](POINT pt) { return ScrollCaptureOverlay::instance().isPointInControlZone(pt); };
                    ScrollCaptureOverlay::instance().show(rc); sc.start(opts);
                    if (!sc.isRunning()) ScrollCaptureOverlay::instance().hide();
                } else if (action == "switchDirection") { sc.switchDirection(parseMode(params.value("mode", std::string{"auto"})));
                } else if (action == "toggleAutoScroll") { sc.toggleAutoScroll();
                } else if (action == "undo") { sc.undoLastSegment();
                } else if (action == "finish") { sc.requestFinish(ScrollFinishAction::Copy);
                } else if (action == "cancel") { sc.requestCancel(); }
                const SIZE dims = sc.stitchedDimensions();
                return {{"success", true}, {"running", sc.isRunning()}, {"frameCount", sc.currentFrameCount()},
                        {"width", dims.cx}, {"height", dims.cy}, {"overlapLost", sc.isOverlapLost()},
                        {"runtimeState", static_cast<int>(sc.runtimeState())}, {"mode", static_cast<int>(sc.mode())}};
            });
        });

        mb.registerHandler("capture.inspectPinOcrState", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            return callOnUiThread([params]() -> nlohmann::json {
                auto pin = tools3000::capture::PinWindow::latestInstance();
                if (!pin || !pin->isAlive()) {
                    return {{"success", false}, {"error", "no active pin window"}};
                }
                if (params.contains("mockBlocks") && params["mockBlocks"].is_array()) {
                    std::vector<tools3000::capture::PinOcrBlock> blocks;
                    for (const auto& item : params["mockBlocks"]) {
                        tools3000::capture::PinOcrBlock b;
                        b.text = item.value("text", "");
                        b.origBox = cv::Rect(
                            item.value("x", 0),
                            item.value("y", 0),
                            item.value("w", 40),
                            item.value("h", 18));
                        b.layoutRegionId = item.value("layoutRegionId", 0);
                        b.alignedRowId = item.value("alignedRowId", -1);
                        blocks.push_back(std::move(b));
                    }
                    pin->setOcrBlocksForTest(std::move(blocks));
                }
                if (params.contains("mockQrCodes") && params["mockQrCodes"].is_array()) {
                    std::vector<tools3000::ocr::OcrQrResult> qrs;
                    for (const auto& item : params["mockQrCodes"]) {
                        tools3000::ocr::OcrQrResult q;
                        q.text = item.value("text", "");
                        q.boundingBox = cv::Rect(
                            item.value("x", 0),
                            item.value("y", 0),
                            item.value("w", 48),
                            item.value("h", 48));
                        qrs.push_back(std::move(q));
                    }
                    pin->setQrCodesForTest(std::move(qrs));
                }
                if (params.value("copyTable", false)) {
                    pin->copySelectedOrAllAsTable();
                }
                if (params.value("selectAll", false)) {
                    pin->selectAllText();
                }
                if (params.value("copySelected", false)) {
                    pin->copySelectedText();
                }
                if (params.value("copyAll", false)) {
                    pin->copyAllText();
                }
                if (params.value("extractText", false)) {
                    pin->extractText();
                }
                if (params.value("openComparisonPanel", false)) {
                    pin->openOcrComparisonPanel();
                }
                if (params.value("clearSelection", false)) {
                    pin->clearTextSelection();
                }
                if (params.value("toggleSelectionMode", false)) {
                    pin->toggleTextSelectionMode();
                }
                if (params.value("triggerEnsureOcr", false)) {
                    pin->ensureOcrExecutedAsync();
                }
                if (params.contains("setTheme") && params["setTheme"].is_string()) {
                    tools3000::core::ConfigManager::instance().set<std::string>(
                        "/general/theme", params["setTheme"].get<std::string>());
                }
                if (params.contains("forceHover") && params["forceHover"].is_boolean()) {
                    pin->forceHoverStateForTest(params["forceHover"].get<bool>());
                }
                if (params.contains("setScale") && params["setScale"].is_number()) {
                    pin->setScale(params["setScale"].get<float>());
                }
                if (params.contains("setOpacity") && params["setOpacity"].is_number()) {
                    pin->setOpacity(params["setOpacity"].get<float>());
                }
                if (params.contains("setOcrInFlight") && params["setOcrInFlight"].is_boolean()) {
                    pin->setOcrInFlightForTest(params["setOcrInFlight"].get<bool>());
                }
                if (params.contains("setMarkupColorIndex") && params["setMarkupColorIndex"].is_number_integer()) {
                    pin->setTextMarkupColorIndex(params["setMarkupColorIndex"].get<int>());
                }
                if (params.contains("annotateMode") && params["annotateMode"].is_string()) {
                    const std::string modeStr = params["annotateMode"].get<std::string>();
                    if (modeStr == "highlight") {
                        pin->annotateSelectedText(tools3000::capture::TextMarkupMode::Highlight);
                    } else if (modeStr == "wavy") {
                        pin->annotateSelectedText(tools3000::capture::TextMarkupMode::WavyUnderline);
                    } else if (modeStr == "underline") {
                        pin->annotateSelectedText(tools3000::capture::TextMarkupMode::StraightUnderline);
                    }
                }
                if (params.value("undoMarkup", false)) {
                    pin->undoPinMarkup();
                }
                if (params.value("redoMarkup", false)) {
                    pin->redoPinMarkup();
                }
                if (params.value("startTextReplace", false)) {
                    pin->startInPlaceTextReplace();
                }
                if (params.contains("replaceTypeText") && params["replaceTypeText"].is_string()) {
                    const std::wstring typed = tools3000::core::WinUtils::utf8ToWstring(
                        params["replaceTypeText"].get<std::string>());
                    for (wchar_t ch : typed) {
                        pin->handleTextReplaceChar(ch);
                    }
                }
                if (params.contains("commitTextReplace") && params["commitTextReplace"].is_boolean()) {
                    pin->commitInPlaceTextReplace(params["commitTextReplace"].get<bool>());
                }
                if (params.value("forceRender", false)) {
                    pin->renderForTest();
                }
                if (params.contains("applyEditedRects") && params["applyEditedRects"].is_array()) {
                    const cv::Mat cleanBase = pin->cleanBaseImage().empty()
                        ? pin->sourceImage().clone()
                        : pin->cleanBaseImage().clone();
                    tools3000::capture::MarkupEngine engine;
                    engine.setBaseImage(cleanBase);
                    if (params.value("appendExistingMarkup", true)) {
                        engine.importElements(pin->markupElements());
                    }
                    for (const auto& item : params["applyEditedRects"]) {
                        const int x1 = item.value("x1", 0);
                        const int y1 = item.value("y1", 0);
                        const int x2 = item.value("x2", 20);
                        const int y2 = item.value("y2", 20);
                        tools3000::capture::MarkupColor col{
                            static_cast<uint8_t>(std::clamp(item.value("r", 239), 0, 255)),
                            static_cast<uint8_t>(std::clamp(item.value("g", 68), 0, 255)),
                            static_cast<uint8_t>(std::clamp(item.value("b", 68), 0, 255)),
                            255
                        };
                        auto* rectElem = engine.drawRectangle(cv::Point(x1, y1), cv::Point(x2, y2), col, 2.0f);
                        if (rectElem && item.value("fill", false)) {
                            rectElem->fill = true;
                        }
                    }
                    const cv::Mat precomp = engine.getCompositeImage(false);
                    pin->applyEditedMarkup(cleanBase, engine.exportElements(), precomp);
                }
                RECT winRc{};
                if (pin->hwnd()) GetWindowRect(pin->hwnd(), &winRc);
                int sampleB = -1, sampleG = -1, sampleR = -1;
                if (params.contains("sampleX") && params.contains("sampleY") && !pin->sourceImage().empty()) {
                    const int sx = std::clamp(params.value("sampleX", 0), 0, pin->sourceImage().cols - 1);
                    const int sy = std::clamp(params.value("sampleY", 0), 0, pin->sourceImage().rows - 1);
                    const cv::Mat& srcImg = pin->sourceImage();
                    if (srcImg.channels() >= 3) {
                        const uint8_t* rowPtr = srcImg.ptr<uint8_t>(sy) + sx * srcImg.channels();
                        sampleB = rowPtr[0];
                        sampleG = rowPtr[1];
                        sampleR = rowPtr[2];
                    }
                }
                const auto tbRect = pin->hoverToolbarRect();
                const auto txtRect = pin->textButtonRect();
                const auto invRect = pin->invertButtonRect();
                const auto& extBar = tools3000::capture::PinFloatingBarWindow::instance();
                const bool extBarActive = extBar.isVisible() && extBar.ownerHwnd() == pin->hwnd();
                const RECT extPanelRc = extBarActive ? extBar.panelScreenRect() : RECT{};
                const double effectiveToolbarW = (tbRect.right > tbRect.left)
                    ? static_cast<double>(tbRect.right - tbRect.left)
                    : static_cast<double>((std::max)(0L, extPanelRc.right - extPanelRc.left));
                const double effectiveToolbarH = (tbRect.bottom > tbRect.top)
                    ? static_cast<double>(tbRect.bottom - tbRect.top)
                    : static_cast<double>((std::max)(0L, extPanelRc.bottom - extPanelRc.top));
                const bool effectiveToolbarIsDark = extBarActive ? extBar.lastRenderedIsDark() : pin->lastToolbarIsDark();
                RECT extTextBtnRc{}, extInvertBtnRc{}, extGroupBtnRc{};
                const bool hasExtTextBtn = extBarActive && extBar.itemScreenRectByCommand(4 /*kPinBtnText*/, extTextBtnRc);
                const bool hasExtInvertBtn = extBarActive && extBar.itemScreenRectByCommand(2 /*kPinBtnInvert*/, extInvertBtnRc);
                const bool hasExtGroupBtn = extBarActive && extBar.itemScreenRectByCommand(9 /*kPinBtnGroupBadge*/, extGroupBtnRc);
                const auto& borderChrome = tools3000::capture::PinBorderChromeWindow::instance();
                const bool borderActiveForPin = borderChrome.isVisibleFor(pin->hwnd());
                const RECT borderTopStrip = borderActiveForPin
                    ? borderChrome.activeStripRectForOwnerForTest(pin->hwnd(), 0)
                    : RECT{};
                const auto copyFloatingRect = pin->copyFloatingButtonRect();
                const auto copyTblRect = pin->copyTableFloatingButtonRect();
                const auto openPnlRect = pin->openPanelFloatingButtonRect();
                const auto hlRect = pin->highlightFloatingButtonRect();
                const auto wavyRect = pin->wavyFloatingButtonRect();
                const auto ulRect = pin->underlineFloatingButtonRect();
                const auto trRect = pin->textReplaceFloatingButtonRect();
                const auto trDragRect = pin->textReplaceDragHandleRect();
                const auto undoFloatingRect = pin->undoFloatingButtonRect();
                std::string latestTextReplaceText;
                double latestTextReplaceOffsetX = 0.0;
                double latestTextReplaceOffsetY = 0.0;
                for (auto it = pin->markupElements().rbegin(); it != pin->markupElements().rend(); ++it) {
                    if (it->tool == tools3000::capture::MarkupTool::TextReplace) {
                        latestTextReplaceText = it->text;
                        latestTextReplaceOffsetX = it->replaceOffsetX;
                        latestTextReplaceOffsetY = it->replaceOffsetY;
                        break;
                    }
                }
                return {
                    {"success", true},
                    {"pinHwnd", static_cast<std::uint64_t>(reinterpret_cast<std::uintptr_t>(pin->hwnd()))},
                    {"textSelectionMode", pin->isTextSelectionMode()},
                    {"selectedBlockCount", static_cast<int>(pin->selectedTextBlockCount())},
                    {"selectedText", pin->selectedTextUtf8()},
                    {"hasDetectedTable", pin->hasDetectedTable()},
                    {"qrCodeCount", static_cast<int>(pin->qrCodeCount())},
                    {"hoveredBlockIndex", pin->hoveredBlockIndex()},
                    {"copyTableBtnVisible", copyTblRect.right > copyTblRect.left},
                    {"openPanelBtnVisible", openPnlRect.right > openPnlRect.left},
                    {"highlightBtnVisible", hlRect.right > hlRect.left},
                    {"wavyBtnVisible", wavyRect.right > wavyRect.left},
                    {"underlineBtnVisible", ulRect.right > ulRect.left},
                    {"textReplaceBtnVisible", trRect.right > trRect.left},
                    {"editingTextReplace", pin->isEditingTextReplace()},
                    {"latestTextReplaceText", latestTextReplaceText},
                    {"latestTextReplaceOffsetX", latestTextReplaceOffsetX},
                    {"latestTextReplaceOffsetY", latestTextReplaceOffsetY},
                    {"trDragHandleVisible", trDragRect.right > trDragRect.left},
                    {"trDragHandleCenterX", static_cast<int>(std::lround((trDragRect.left + trDragRect.right) * 0.5f))},
                    {"trDragHandleCenterY", static_cast<int>(std::lround((trDragRect.top + trDragRect.bottom) * 0.5f))},
                    {"undoBtnVisible", undoFloatingRect.right > undoFloatingRect.left},
                    {"canUndoPinMarkup", pin->canUndoPinMarkup()},
                    {"canRedoPinMarkup", pin->canRedoPinMarkup()},
                    {"textMarkupColorIndex", pin->textMarkupColorIndex()},
                    {"ocrReady", pin->isOcrReady()},
                    {"ocrInFlight", pin->isOcrInFlight()},
                    {"ocrRunCount", pin->ocrRunCount()},
                    {"ocrPanelText", tools3000::ocr::OcrResultWindow::instance().currentTextUtf8()},
                    {"globalOcrWorkers", tools3000::capture::PinWindow::globalActiveOcrWorkerCount()},
                    {"origWidth", pin->origWidth()},
                    {"origHeight", pin->origHeight()},
                    {"scale", pin->scale()},
                    {"cleanWidth", pin->cleanBaseImage().cols},
                    {"cleanHeight", pin->cleanBaseImage().rows},
                    {"sourceWidth", pin->sourceImage().cols},
                    {"sourceHeight", pin->sourceImage().rows},
                    {"markupCount", static_cast<int>(pin->markupElements().size())},
                    {"windowWidth", static_cast<int>(winRc.right - winRc.left)},
                    {"windowHeight", static_cast<int>(winRc.bottom - winRc.top)},
                    {"sampleB", sampleB},
                    {"sampleG", sampleG},
                    {"sampleR", sampleR},
                    {"isGeneratedCard", pin->isGeneratedCard()},
                    {"groupId", pin->groupId()},
                    {"pinnedSourceText", tools3000::core::WinUtils::wstringToUtf8(pin->pinnedSourceText())},
                    {"hoverToolbarVisible", pin->isHoverToolbarVisible()},
                    {"inCanvasToolbarVisible", tbRect.right > tbRect.left && tbRect.bottom > tbRect.top},
                    {"externalToolbarVisible", extBarActive},
                    {"toolbarExternalHwnd", static_cast<std::uint64_t>(reinterpret_cast<std::uintptr_t>(extBarActive ? extBar.hwnd() : nullptr))},
                    {"toolbarDockSide", extBarActive ? static_cast<int>(extBar.activeDockSide()) : -1},
                    {"toolbarPanelLeft", static_cast<int>(extPanelRc.left)},
                    {"toolbarPanelTop", static_cast<int>(extPanelRc.top)},
                    {"toolbarPanelRight", static_cast<int>(extPanelRc.right)},
                    {"toolbarPanelBottom", static_cast<int>(extPanelRc.bottom)},
                    {"toolbarWidth", effectiveToolbarW},
                    {"toolbarHeight", effectiveToolbarH},
                    {"textBtnCenterX", static_cast<int>(std::lround((txtRect.left + txtRect.right) * 0.5f))},
                    {"textBtnCenterY", static_cast<int>(std::lround((txtRect.top + txtRect.bottom) * 0.5f))},
                    {"invertBtnCenterX", static_cast<int>(std::lround((invRect.left + invRect.right) * 0.5f))},
                    {"invertBtnCenterY", static_cast<int>(std::lround((invRect.top + invRect.bottom) * 0.5f))},
                    {"extTextBtnScreenX", hasExtTextBtn ? static_cast<int>((extTextBtnRc.left + extTextBtnRc.right) / 2) : 0},
                    {"extTextBtnScreenY", hasExtTextBtn ? static_cast<int>((extTextBtnRc.top + extTextBtnRc.bottom) / 2) : 0},
                    {"extInvertBtnScreenX", hasExtInvertBtn ? static_cast<int>((extInvertBtnRc.left + extInvertBtnRc.right) / 2) : 0},
                    {"extInvertBtnScreenY", hasExtInvertBtn ? static_cast<int>((extInvertBtnRc.top + extInvertBtnRc.bottom) / 2) : 0},
                    {"extGroupBtnScreenX", hasExtGroupBtn ? static_cast<int>((extGroupBtnRc.left + extGroupBtnRc.right) / 2) : 0},
                    {"extGroupBtnScreenY", hasExtGroupBtn ? static_cast<int>((extGroupBtnRc.top + extGroupBtnRc.bottom) / 2) : 0},
                    {"borderChromeVisible", borderActiveForPin},
                    {"borderChromeCaptureExcluded", borderActiveForPin && borderChrome.isCaptureExcluded()},
                    {"borderChromeTopStripBottom", static_cast<int>(borderTopStrip.bottom)},
                    {"showBorder", pin->showBorder()},
                    {"showShadow", pin->showShadow()},
                    {"isBorderlessPure", pin->isBorderlessPureMode()},
                    {"copyFloatingCenterX", static_cast<int>(std::lround((copyFloatingRect.left + copyFloatingRect.right) * 0.5f))},
                    {"copyFloatingCenterY", static_cast<int>(std::lround((copyFloatingRect.top + copyFloatingRect.bottom) * 0.5f))},
                    {"pressedToolbarBtn", pin->pressedToolbarBtn()},
                    {"isDragging", pin->isDragging()},
                    {"isInverted", pin->isInverted()},
                    {"isFolded", pin->isFolded()},
                    {"opacity", pin->opacity()},
                    {"lastChromeIsDark", pin->lastChromeIsDark()},
                    {"lastToolbarIsDark", effectiveToolbarIsDark},
                    {"lastRenderedPixelGrid", pin->lastRenderedPixelGrid()},
                    {"lastRenderedOcrBadge", pin->lastRenderedOcrBadge()},
                    {"activeHudBadgeText", tools3000::core::WinUtils::wstringToUtf8(pin->activeHudBadgeText())}
                };
            });
        });

        mb.registerHandler("capture.pinGroupControl", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            return callOnUiThread([params]() -> nlohmann::json {
                tools3000::capture::PinGroupPalette::ensureLoadedFromConfig();
                int autoAssignedGroup = 0;
                bool metaChanged = false;

                if (params.contains("updateGroupMeta") && params["updateGroupMeta"].is_object()) {
                    const auto& meta = params["updateGroupMeta"];
                    const int gid = meta.value("id", 0);
                    if (gid >= tools3000::capture::PinGroupConstants::kMinGroupId &&
                        gid <= tools3000::capture::PinGroupConstants::kMaxGroupId) {
                        std::optional<std::wstring> newName;
                        std::optional<std::string> newColor;
                        if (meta.contains("name") && meta["name"].is_string()) {
                            newName = tools3000::core::WinUtils::utf8ToWstring(meta["name"].get<std::string>());
                        }
                        if (meta.contains("colorHex") && meta["colorHex"].is_string()) {
                            newColor = meta["colorHex"].get<std::string>();
                        }
                        std::optional<std::wstring_view> nameView = newName.has_value()
                            ? std::optional<std::wstring_view>(*newName) : std::nullopt;
                        std::optional<std::string_view> colorView = newColor.has_value()
                            ? std::optional<std::string_view>(*newColor) : std::nullopt;
                        if (tools3000::capture::PinGroupPalette::setGroupCustomization(gid, nameView, colorView)) {
                            if (meta.value("ensureCreated", false)) {
                                tools3000::capture::PinWindow::ensureExplicitGroupCreated(gid);
                            }
                            metaChanged = true;
                        }
                    }
                }
                if (params.contains("renameGroup") && params["renameGroup"].is_object()) {
                    const auto& rn = params["renameGroup"];
                    const int gid = rn.value("id", 0);
                    if (rn.contains("name") && rn["name"].is_string()) {
                        const std::wstring wname = tools3000::core::WinUtils::utf8ToWstring(rn["name"].get<std::string>());
                        if (tools3000::capture::PinGroupPalette::setGroupName(gid, wname)) {
                            metaChanged = true;
                        }
                    }
                }
                if (params.contains("recolorGroup") && params["recolorGroup"].is_object()) {
                    const auto& rc = params["recolorGroup"];
                    const int gid = rc.value("id", 0);
                    if (rc.contains("colorHex") && rc["colorHex"].is_string()) {
                        if (tools3000::capture::PinGroupPalette::setGroupColor(gid, rc["colorHex"].get<std::string>())) {
                            metaChanged = true;
                        }
                    }
                }
                if (params.contains("resetGroupMeta") && params["resetGroupMeta"].is_number_integer()) {
                    tools3000::capture::PinGroupPalette::resetGroupCustomization(params["resetGroupMeta"].get<int>());
                    metaChanged = true;
                }
                if (params.value("resetAllGroupMeta", false)) {
                    tools3000::capture::PinGroupPalette::resetAllCustomizations();
                    metaChanged = true;
                }
                int createdGroup = 0;
                size_t affectedCount = 0;
                if (params.contains("assignLatestGroup") && params["assignLatestGroup"].is_number_integer()) {
                    if (auto pin = tools3000::capture::PinWindow::latestInstance()) {
                        pin->setGroupId(params["assignLatestGroup"].get<int>());
                    }
                }
                if (params.value("createNewGroup", false)) {
                    const bool assignLatest = params.value("assignLatestToNewGroup", false);
                    auto targetPin = assignLatest ? tools3000::capture::PinWindow::latestInstance() : nullptr;
                    createdGroup = tools3000::capture::PinWindow::createAndActivateNewGroup(targetPin.get());
                }
                if (params.value("autoGroupUngrouped", false)) {
                    autoAssignedGroup = tools3000::capture::PinWindow::groupAllUngrouped();
                }
                if (params.contains("filterGroup") && params["filterGroup"].is_number_integer()) {
                    tools3000::capture::PinWindow::setActiveGroupFilter(params["filterGroup"].get<int>());
                }
                if (params.contains("arrangeGroup") && params["arrangeGroup"].is_number_integer()) {
                    tools3000::capture::PinWindow::arrangeGroup(params["arrangeGroup"].get<int>());
                }
                if (params.contains("dissolveGroup") && params["dissolveGroup"].is_number_integer()) {
                    affectedCount = tools3000::capture::PinWindow::dissolveGroup(params["dissolveGroup"].get<int>());
                }
                if (params.contains("setGroupBarMode") && params["setGroupBarMode"].is_string()) {
                    const auto mode = tools3000::capture::PinGroupBarOverlay::parseDisplayMode(
                        params["setGroupBarMode"].get<std::string>());
                    tools3000::core::ConfigManager::instance().set(
                        "/capture/pinGroupBarMode",
                        std::string(tools3000::capture::PinGroupBarOverlay::displayModeToString(mode)));
                    tools3000::capture::PinWindow::refreshAllVisualsAndGroupBar();
                }
                if (params.contains("closeGroup") && params["closeGroup"].is_number_integer()) {
                    affectedCount = tools3000::capture::PinWindow::closeGroup(params["closeGroup"].get<int>());
                }
                if (params.value("toggleHideAll", false)) {
                    tools3000::capture::PinWindow::toggleHideAll();
                }
                if (params.value("arrangeAll", false)) {
                    tools3000::capture::PinWindow::arrangeAll();
                }
                if (params.value("closeAll", false)) {
                    tools3000::capture::PinWindow::closeAll();
                }

                const bool zh = tools3000::core::isUiLanguageChinese();
                nlohmann::json groupCounts = nlohmann::json::array();
                nlohmann::json groupsJson = nlohmann::json::array();
                if (metaChanged) {
                    tools3000::capture::PinWindow::refreshAllVisualsAndGroupBar();
                }
                const int activeFilter = tools3000::capture::PinWindow::activeGroupFilter();
                nlohmann::json catalogJson = nlohmann::json::array();
                nlohmann::json palettePresetsJson = nlohmann::json::array();
                const auto& presets = tools3000::capture::PinGroupPalette::presetPaletteHexes();
                for (int idx = 0; idx < static_cast<int>(presets.size()); ++idx) {
                    palettePresetsJson.push_back({
                        {"slot", idx + 1},
                        {"hex", std::string(presets[static_cast<size_t>(idx)])},
                        {"name", tools3000::core::WinUtils::wstringToUtf8(
                            std::wstring(tools3000::capture::PinGroupPalette::presetColorName(idx + 1, zh)))}
                    });
                }
                for (int g = 0; g <= tools3000::capture::PinGroupConstants::kMaxGroupId; ++g) {
                    const int cnt = static_cast<int>(tools3000::capture::PinWindow::countInGroup(g));
                    groupCounts.push_back(cnt);
                    if (g >= tools3000::capture::PinGroupConstants::kMinGroupId) {
                        const bool isCreated = tools3000::capture::PinWindow::isExplicitGroupCreated(g);
                        const bool hasCustom = tools3000::capture::PinGroupPalette::hasCustomization(g);
                        auto buildEntry = [&]() -> nlohmann::json {
                            return {
                                {"id", g},
                                {"count", cnt},
                                {"explicitCreated", isCreated},
                                {"hasCustomization", hasCustom},
                                {"shortLabel", tools3000::core::WinUtils::wstringToUtf8(
                                    tools3000::capture::PinGroupPalette::shortLabel(g, zh))},
                                {"fullLabel", tools3000::core::WinUtils::wstringToUtf8(
                                    tools3000::capture::PinGroupPalette::fullLabel(g, zh))},
                                {"customName", tools3000::core::WinUtils::wstringToUtf8(
                                    tools3000::capture::PinGroupPalette::customName(g))},
                                {"customColorHex", tools3000::capture::PinGroupPalette::customColorHex(g)},
                                {"defaultColorHex", tools3000::capture::PinGroupPalette::defaultHex(g)},
                                {"colorHex", tools3000::capture::PinGroupPalette::accentHex(g)}
                            };
                        };
                        if (g <= tools3000::capture::PinGroupConstants::kDefaultQuickGroupCount ||
                            cnt > 0 || isCreated || activeFilter == g || hasCustom) {
                            catalogJson.push_back(buildEntry());
                        }
                        if (cnt > 0 || isCreated || activeFilter == g || hasCustom) {
                            groupsJson.push_back({
                                {"id", g},
                                {"count", cnt},
                                {"explicitCreated", isCreated},
                                {"shortLabel", tools3000::core::WinUtils::wstringToUtf8(
                                    tools3000::capture::PinGroupPalette::shortLabel(g, zh))},
                                {"fullLabel", tools3000::core::WinUtils::wstringToUtf8(
                                    tools3000::capture::PinGroupPalette::fullLabel(g, zh))},
                                {"customName", tools3000::core::WinUtils::wstringToUtf8(
                                    tools3000::capture::PinGroupPalette::customName(g))},
                                {"customColorHex", tools3000::capture::PinGroupPalette::customColorHex(g)},
                                {"defaultColorHex", tools3000::capture::PinGroupPalette::defaultHex(g)},
                                {"hasCustomization", hasCustom},
                                {"colorHex", tools3000::capture::PinGroupPalette::accentHex(g)}
                            });
                        }
                    }
                }
                const int ungroupedCount = groupCounts.empty() ? 0 : groupCounts[0].get<int>();
                auto latest = tools3000::capture::PinWindow::latestInstance();
                return {
                    {"success", true},
                    {"totalCount", static_cast<int>(tools3000::capture::PinWindow::count())},
                    {"ungroupedCount", ungroupedCount},
                    {"activeFilter", activeFilter},
                    {"allHidden", tools3000::capture::PinWindow::isAllHidden()},
                    {"groupBarVisible", tools3000::capture::PinGroupBarOverlay::instance().isVisible()},
                    {"groupBarMode", tools3000::capture::PinGroupBarOverlay::displayModeToString(
                        tools3000::capture::PinGroupBarOverlay::loadConfiguredDisplayMode())},
                    {"latestGroupId", latest ? latest->groupId() : 0},
                    {"latestHwnd", latest ? static_cast<std::uint64_t>(reinterpret_cast<std::uintptr_t>(latest->hwnd())) : 0ULL},
                    {"autoAssignedGroup", autoAssignedGroup},
                    {"createdGroup", createdGroup},
                    {"affectedCount", static_cast<int>(affectedCount)},
                    {"maxGroupId", tools3000::capture::PinGroupConstants::kMaxGroupId},
                    {"nextAvailableGroupId", tools3000::capture::PinWindow::nextAvailableGroupId()},
                    {"palettePresets", std::move(palettePresetsJson)},
                    {"catalog", std::move(catalogJson)},
                    {"groupCounts", std::move(groupCounts)},
                    {"groups", std::move(groupsJson)}
                };
            });
        });

        mb.registerHandler("history.getAll", [](const nlohmann::json& params) -> nlohmann::json {
            auto result = nlohmann::json::parse(
                tools3000::capture::CaptureHistory::instance().toMetadataJson());
            if (!params.value("includeThumbnails", false)) return result;

            auto& hist = tools3000::capture::CaptureHistory::instance();
            for (auto& metadata : result) {
                const uint64_t id = metadata.value("id", static_cast<uint64_t>(0));
                const auto thumb = (id > 0)
                    ? hist.getThumbnailById(id)
                    : hist.getThumbnail(metadata.value("index", -1));
                if (!thumb || thumb->empty()) continue;
                std::vector<uint8_t> buffer;
                if (cv::imencode(".png", *thumb, buffer)) {
                    metadata["base64"] = tools3000::core::WinUtils::base64Encode(buffer);
                }
            }
            return result;
        });

        mb.registerHandler("history.remove", [](const nlohmann::json& params) -> nlohmann::json {
            const uint64_t id = params.value("id", static_cast<uint64_t>(0));
            const int index = params.value("index", -1);
            auto& hist = tools3000::capture::CaptureHistory::instance();
            const bool removed = (id > 0) ? hist.removeById(id) : hist.remove(index);
            if (!removed) {
                return {{"success", false}, {"error", "history entry not found"}};
            }
            return {
                {"success", true},
                {"count", hist.count()}
            };
        });

        mb.registerHandler("history.clear", [](const nlohmann::json&) -> nlohmann::json {
            tools3000::capture::CaptureHistory::instance().clear();
            return {{"success", true}};
        });

        mb.registerHandler("history.pushMemoryEntry", [](const nlohmann::json& params) -> nlohmann::json {
            const int width = std::clamp(params.value("width", 64), 1, 4096);
            const int height = std::clamp(params.value("height", 48), 1, 4096);
            const int b = std::clamp(params.value("b", 180), 0, 255);
            const int g = std::clamp(params.value("g", 110), 0, 255);
            const int r = std::clamp(params.value("r", 45), 0, 255);
            cv::Mat synthetic(height, width, CV_8UC3, cv::Scalar(b, g, r));
            CaptureRegion reg{10, 20, width, height};
            tools3000::capture::CaptureHistory::instance().push(synthetic, reg, "");
            return {
                {"success", true},
                {"count", tools3000::capture::CaptureHistory::instance().count()}
            };
        });

        mb.registerHandler("history.open", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            const uint64_t id = params.value("id", static_cast<uint64_t>(0));
            const int index = params.value("index", -1);
            auto& hist = tools3000::capture::CaptureHistory::instance();
            const auto entry = (id > 0) ? hist.getById(id) : hist.get(index);
            if (!entry || entry->image.empty()) {
                return {{"success", false}, {"error", "history entry not found"}};
            }
            return callOnUiThread([entry]() -> nlohmann::json {
                const auto& reg = entry->region;
                const auto pin = tools3000::capture::PinWindow::createWithAutoFit(
                    entry->image, tools3000::capture::PinSpawnOrigin::CaptureHistory, nullptr, (reg.width > 0 && reg.height > 0) ? &reg : nullptr);
                return {{"success", static_cast<bool>(pin)}};
            });
        });

        mb.registerHandler("history.setStarred", [](const nlohmann::json& params) -> nlohmann::json {
            const uint64_t id = params.value("id", static_cast<uint64_t>(0));
            const bool starred = params.value("starred", false);
            if (id == 0) {
                return {{"success", false}, {"error", "history entry id is required"}};
            }
            auto& hist = tools3000::capture::CaptureHistory::instance();
            const bool ok = hist.setStarred(id, starred);
            if (!ok) {
                return {{"success", false}, {"error", "history entry not found"}};
            }
            tools3000::core::MessageBridge::instance().pushEvent("capture:historyChanged", {
                {"id", id},
                {"starred", starred},
                {"count", hist.count()}
            });
            return {{"success", true}, {"id", id}, {"starred", starred}};
        });

        mb.registerHandler("history.editMarkup", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            const uint64_t id = params.value("id", static_cast<uint64_t>(0));
            const int index = params.value("index", -1);
            auto& hist = tools3000::capture::CaptureHistory::instance();
            const auto entry = (id > 0) ? hist.getById(id) : hist.get(index);
            if (!entry || entry->image.empty()) {
                return {{"success", false}, {"error", "history entry not found"}};
            }
            return callOnUiThread([entry]() -> nlohmann::json {
                const bool started = tools3000::capture::CaptureOverlay::instance().startEditHistoryImage(
                    entry->image, entry->region, entry->sourceApp, entry->windowTitle);
                return {{"success", started}};
            });
        });

        mb.registerHandler("capture.hasImageSidecar", [](const nlohmann::json& params) -> nlohmann::json {
            const std::string p = params.value("path", std::string{});
            const bool ok = !p.empty() && tools3000::capture::MarkupSidecarStore::hasSidecarForImageFile(
                std::filesystem::path(tools3000::core::WinUtils::utf8ToWstring(p)));
            return {{"success", true}, {"hasSidecar", ok}};
        });
        mb.registerHandler("capture.editImageWithSidecar", [callOnUiThread](const nlohmann::json& params) -> nlohmann::json {
            const std::string p = params.value("path", std::string{});
            if (p.empty()) return {{"success", false}, {"error", "image path is required"}};
            const std::wstring wp = tools3000::core::WinUtils::utf8ToWstring(p);
            const std::string app = params.value("sourceApp", std::string{});
            const std::string title = params.value("windowTitle", std::string{});
            return callOnUiThread([wp, app, title]() -> nlohmann::json {
                return {{"success", tools3000::capture::CaptureOverlay::instance().startEditImageFileWithSidecar(wp, app, title)}};
            });
        });

        tools3000::capture::MarkupSidecarStore::registerEditableLayersRpcHandlers();
        m_clipboardImagesDeletedSubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::ClipboardImagesDeletedEvent>(
            [](const tools3000::core::ClipboardImagesDeletedEvent& ev) {
                tools3000::capture::MarkupSidecarStore::enqueueAsyncDeleteForImages(ev.imagePaths, ev.preloadedPngBytes);
            });

        for (const char* asyncMethod : {
                 "recording.getCapabilities", "recording.getEncoderCapabilities", "capture.hasImageSidecar",
                 "ocr.recognizeImageFile", "ocr.importOfflinePack", "ocr.rescanModels",
                 "capture.importAiInpaintModel", "capture.rescanAiInpaintModel", "capture.pinImageFile",
                 "capture.copyHistoryItem", "capture.saveHistoryItemAs", "history.getAll",
                 "translate.testConnection", "translate.multiTranslate", "translate.lookupWord",
                 "translate.exportVocab", "ocr.recognizeVlm", "ocr.testCustomVlm"}) {
            mb.markMethodAsync(asyncMethod);
        }

        PinWindow::initializeSessionPersistence(
            tools3000::core::WinUtils::previousSessionEndedUncleanly(),
            [](size_t count, bool fromCrash) {
                if (!fromCrash || count == 0) return;
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::trFmtW(L"已从上次异常退出中自动恢复 {0} 张贴图", L"Recovered {0} pin(s) from unexpected shutdown", {std::to_wstring(count)})});
            });
        StudioPreviewWindow::instance().tryRecoverPendingSessionOnStartup(handleStudioPreviewCompleted);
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
        unregisterGestureSpatialCaptureHandlers(bus, m_regionOcrSilentCopySubscription);
        bus.unsubscribeAndWait(m_screenshotSubscription);
        bus.unsubscribeAndWait(m_recordingSubscription);
        bus.unsubscribeAndWait(m_ocrSubscription);
        bus.unsubscribeAndWait(m_translateCaptureSubscription);
        bus.unsubscribeAndWait(m_themeSubscription);
        bus.unsubscribeAndWait(m_pinImageFileSubId);
        bus.unsubscribeAndWait(m_pinTextSubId);
        bus.unsubscribeAndWait(m_imageNoteSyncSubId);
        bus.unsubscribeAndWait(m_clipboardImagesDeletedSubId);
        m_screenshotSubscription = 0; m_recordingSubscription = 0; m_ocrSubscription = 0; m_translateCaptureSubscription = 0;
        m_pinImageFileSubId = 0; m_pinTextSubId = 0; m_imageNoteSyncSubId = 0; m_clipboardImagesDeletedSubId = 0;
        MarkupSidecarStore::shutdownAsyncDeleteWorker();
        if (m_configChangeId != 0) {
            tools3000::core::ConfigManager::instance().removeOnChange(m_configChangeId);
            m_configChangeId = 0;
        }
        m_themeSubscription = 0;

        // 阶段 1: 先取消并等待(join)所有后台异步 OCR、长截图、录屏与捕获工作线程彻底合并，
        // 确保不会再有残留后台线程向 MainThreadDispatcher 投递 UI 回调
        g_ocrPending.store(false);
        (void)g_ocrWorker.joinWhilePumpingSentMessages(3000);
        g_ocrRunning.store(false);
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
    }

private:
    tools3000::core::SubscriptionId m_screenshotSubscription = 0;
    tools3000::core::SubscriptionId m_regionOcrSilentCopySubscription = 0;
    tools3000::core::SubscriptionId m_recordingSubscription = 0;
    tools3000::core::SubscriptionId m_ocrSubscription = 0;
    tools3000::core::SubscriptionId m_translateCaptureSubscription = 0;
    tools3000::core::SubscriptionId m_themeSubscription = 0;
    tools3000::core::SubscriptionId m_pinImageFileSubId = 0;
    tools3000::core::SubscriptionId m_pinTextSubId = 0;
    tools3000::core::SubscriptionId m_imageNoteSyncSubId = 0;
    tools3000::core::SubscriptionId m_clipboardImagesDeletedSubId = 0;
    size_t m_configChangeId = 0;
};

} // namespace tools3000::capture

PLUGIN_API tools3000::core::IPlugin* CreatePlugin() {
    static tools3000::capture::CapturePlugin instance;
    return &instance;
}

PLUGIN_API std::uint32_t GetPluginAbiVersion() {
    return tools3000::core::CurrentPluginAbiVersion;
}
