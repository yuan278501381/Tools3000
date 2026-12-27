#include "capture/CaptureRecorderRegistrar.h"

#include "capture/core/CaptureAudioBridge.h"
#include "capture/core/CaptureRecordSetupModel.h"
#include "capture/core/CaptureRecordTypes.h"
#include "capture/core/ShortcutHintOverlay.h"
#include "capture/core/WatermarkRenderer.h"
#include "capture/editor/CaptureOverlay.h"
#include "capture/recorder/AudioCapture.h"
#include "capture/recorder/CaptureRpcHelpers.h"
#include "capture/recorder/RecordEncoderPolicy.h"
#include "capture/recorder/RecordingEnvironmentGuard.h"
#include "capture/recorder/RecordingIndicator.h"
#include "capture/recorder/ScreenRecorder.h"
#include "capture/recorder/StudioBackdropCatalog.h"
#include "capture/recorder/StudioPreviewWindow.h"
#include "capture/recorder/StudioTimeline.h"
#include "capture/recorder/StudioVideoCompositor.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/HotkeyPolicy.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/utils/WinUtils.h"

#include <windows.h>

#include <algorithm>
#include <chrono>
#include <climits>
#include <cmath>
#include <ctime>
#include <filesystem>
#include <iomanip>
#include <iterator>
#include <sstream>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::capture {

namespace {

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

bool isAutomatedTestSession() {
    wchar_t buf[16]{};
    const DWORD len = GetEnvironmentVariableW(L"TOOLS3000_TEST_MODE", buf, static_cast<DWORD>(std::size(buf)));
    return len > 0 && std::wstring_view(buf, len) == L"1";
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
                                        const bool copied = maybeAutoCopyRecordingFileToClipboard(path);
                                        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                                            formatRecordingSavedToast(isZh, false, copied, stopReason)});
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
            } else {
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

void handleStudioPreviewCompleted(const std::string& savedPath, double savedDur, bool studioExported) {
    const bool zh = tools3000::core::isUiLanguageChinese();
    if (savedPath.empty()) {
        RecordingIndicator::instance().hide();
        tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
            tools3000::core::trWCstrFor(zh, L"已不保存退出，未保留本次录屏", L"Closed without saving recording")});
        return;
    }
    RecordingIndicator::instance().showCompleted(savedPath, savedDur);
    const bool copied = maybeAutoCopyRecordingFileToClipboard(savedPath);
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
        formatRecordingSavedToast(zh, studioExported, copied)});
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
                    const bool copied = maybeAutoCopyRecordingFileToClipboard(path);
                    tools3000::core::EventBus::instance().publish(
                        tools3000::core::ShowToastEvent{formatRecordingSavedToast(isZh, false, copied)});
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

} // namespace

void registerCaptureRecorderModule(CaptureRegistrarContext& ctx) {
    auto& mb = tools3000::core::MessageBridge::instance();
    auto& bus = tools3000::core::EventBus::instance();
    auto& hotkeys = tools3000::core::HotkeyManager::instance();
    const auto runOnUiThread = ctx.runOnUiThread;

    ctx.startRecordingForRegionFn = &startRecordingForRegion;
    setCaptureRegisteredRecordCallback(&startRecordingForRegion);

    CaptureOverlay::instance().setRecordCallback(startRecordingForRegion);
    CaptureAudioBridge::registerEnumerateDevices([]() {
        std::vector<AudioDeviceSummary> out;
        for (const auto& d : AudioCapture::devices()) {
            out.push_back({d.id, d.name, d.systemAudio, d.defaultDevice});
        }
        return out;
    });
    ShortcutHintOverlay::instance().setRecordingActiveChecker([]() {
        return ScreenRecorder::instance().state() != RecordState::Idle;
    });

    auto& indicator = RecordingIndicator::instance();
    indicator.onPause([]() { toggleRecordingPauseWithFeedback(); });
    indicator.onStop([]() { stopRecordingWithFeedback(); });
    indicator.onSnapshot([]() { ScreenRecorder::instance().requestSnapshot(); });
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

    ctx.eventSubscriptions.push_back(
        bus.subscribe<tools3000::core::ActionToggleRecordingEvent>([runOnUiThread](const tools3000::core::ActionToggleRecordingEvent&) {
            runOnUiThread([]() { toggleRecording(); });
        }));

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
            {"copyToClipboard", config.get<bool>("/recording/copyToClipboard", false)},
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
                 key == "hideIndicatorInCapture" || key == "copyToClipboard" ||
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
                key != "hideIndicatorInCapture" && key != "copyToClipboard" &&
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

    StudioPreviewWindow::instance().tryRecoverPendingSessionOnStartup(handleStudioPreviewCompleted);
}

} // namespace tools3000::capture
