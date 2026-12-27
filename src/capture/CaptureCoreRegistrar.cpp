#include "capture/CaptureCoreRegistrar.h"

#include "capture/core/CaptureActionShortcutsConfig.h"
#include "capture/core/CaptureBindings.h"
#include "capture/core/CaptureFeedbackSound.h"
#include "capture/core/CaptureFilenameTemplate.h"
#include "capture/core/CaptureHistory.h"
#include "capture/core/CaptureMarkupPreferences.h"
#include "capture/core/CaptureMultiMonitorPolicy.h"
#include "capture/core/CaptureRecordSetupModel.h"
#include "capture/core/CaptureRecordTypes.h"
#include "capture/core/CaptureRegionHistory.h"
#include "capture/core/CaptureToolbarConfig.h"
#include "capture/core/ClipboardUtils.h"
#include "capture/core/MarkupInpaintPipeline.h"
#include "capture/core/MarkupSidecarStore.h"
#include "capture/core/ShortcutHintOverlay.h"
#include "capture/core/WatermarkRenderer.h"
#include "capture/editor/CaptureOverlay.h"
#include "capture/editor/ScrollCapture.h"
#include "capture/editor/ScrollCaptureOverlay.h"
#include "capture/pin/PinGroupBarOverlay.h"
#include "capture/pin/PinImageContextMenu.h"
#include "capture/pin/PinSessionStore.h"
#include "capture/pin/PinWindow.h"
#include "capture/recorder/RecordingIndicator.h"
#include "capture/recorder/ScreenRecorder.h"
#include "capture/recorder/StudioPreviewWindow.h"
#include "common/AtomicFile.h"
#include "core/config/ConfigManager.h"
#include "core/config/MicroGuideState.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/WinUtils.h"
#include "ocr/OcrResultWindow.h"

#include <opencv2/imgcodecs.hpp>
#include <opencv2/imgproc.hpp>

#include <algorithm>
#include <array>
#include <atomic>
#include <climits>
#include <filesystem>
#include <fstream>
#include <initializer_list>
#include <iterator>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::capture {

namespace {

std::atomic<void (*)(const CaptureRegion&, const RecordSetupOptions&)> g_registeredRecordCallback{nullptr};

void ensureCaptureBeautyDefaultsV2(tools3000::core::ConfigManager& config) {
    if (config.get<int>("/capture/beautyShellDefaultsVersion", 0) >= 2) return;
    const std::string curTheme = config.get<std::string>("/capture/beautyShellTheme", "");
    if (curTheme.empty() || curTheme == "aurora_purple" || curTheme == "studio_slate") {
        config.set<std::string>("/capture/beautyShellTheme", "sunrise_coral");
    }
    config.set<int>("/capture/beautyShellDefaultsVersion", 2);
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

} // namespace

tools3000::core::HotkeyDef configuredHotkey(
    const std::string& name,
    const tools3000::core::HotkeyDef& fallback) {
    const auto text = tools3000::core::ConfigManager::instance().get<std::string>(
        "/hotkeys/" + name, fallback.toString());
    if (text.empty()) return {};
    return tools3000::core::HotkeyDef::fromString(text).value_or(fallback);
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

void setCaptureRegisteredRecordCallback(
    void (*fn)(const CaptureRegion&, const RecordSetupOptions&)) noexcept {
    g_registeredRecordCallback.store(fn, std::memory_order_release);
}

void syncCaptureFullscreenHotkeysExempt() {
    const bool exempt = !tools3000::core::ConfigManager::instance().get<bool>("/capture/autoBypassFullscreen", true);
    auto& hotkeys = tools3000::core::HotkeyManager::instance();
    for (const auto& name : tools3000::core::HotkeyManager::captureFamilyHotkeyNames()) {
        hotkeys.setHotkeyFullscreenExempt(name, exempt);
    }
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
    if (options.afterSelectionAction != "toolbar" && options.afterSelectionAction != "copy" &&
        options.afterSelectionAction != "pin" && options.afterSelectionAction != "ocr" &&
        options.afterSelectionAction != "translate") {
        options.afterSelectionAction = "toolbar";
    }
    options.elementDetectGranularity = config.get<std::string>("/capture/elementDetectGranularity", "standard");
    if (options.elementDetectGranularity != "standard" && options.elementDetectGranularity != "fine") {
        options.elementDetectGranularity = "standard";
    }
    options.captureDelaySeconds = std::clamp(config.get<int>("/capture/captureDelaySeconds", 3), 1, 10);
    // 留空 savePath，交由 ScreenCapture::generateSavePath 在冻屏采集到真实来源应用与窗口标题后按 filenameTemplate 动态求值并读取 saveDirectory
    options.savePath.clear();
    if (const auto cb = g_registeredRecordCallback.load(std::memory_order_acquire)) {
        CaptureOverlay::instance().setRecordCallback(cb);
    }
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

void refreshCaptureAndOcrThemesOnUi() {
    tools3000::capture::CaptureOverlay::instance().reloadThemeColors();
    tools3000::capture::PinWindow::refreshAllVisualsAndGroupBar();
    tools3000::capture::RecordingIndicator::instance().reloadTheme();
    tools3000::capture::StudioPreviewWindow::instance().reloadTheme();
    tools3000::capture::ScrollCaptureOverlay::instance().reloadTheme();
    tools3000::capture::ShortcutHintOverlay::instance().reloadTheme();
    tools3000::ocr::OcrResultWindow::instance().reloadTheme();
}

void registerCaptureCoreModule(CaptureRegistrarContext& ctx) {
    auto& mb = tools3000::core::MessageBridge::instance();
    auto& bus = tools3000::core::EventBus::instance();
    const auto runOnUiThread = ctx.runOnUiThread;

    ctx.eventSubscriptions.push_back(
        bus.subscribe<tools3000::core::ThemeChangedEvent>([runOnUiThread](const tools3000::core::ThemeChangedEvent&) {
            runOnUiThread(refreshCaptureAndOcrThemesOnUi);
        }));

    ctx.configChangeId = tools3000::core::ConfigManager::instance().onChange([runOnUiThread](const std::string& key) {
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
            {"overlayRenderer", tools3000::capture::multi_monitor_policy::overlayRendererPreferenceToString(
                tools3000::capture::multi_monitor_policy::parseOverlayRendererPreference(
                    config.get<std::string>("/capture/overlayRenderer", "auto")))},
            {"copyColorAutoExit", config.get<bool>("/capture/copyColorAutoExit", true)},
            {"scrollAutoStart", config.get<bool>("/capture/scrollAutoStart", false)},
            {"captureDelaySeconds", std::clamp(config.get<int>("/capture/captureDelaySeconds", 3), 1, 10)},
            {"showCrosshair", config.get<bool>("/capture/showCrosshair", false)},
            {"autoDetectWindow", config.get<bool>("/capture/autoDetectWindow", true)},
            {"showShortcutHints", config.get<bool>("/capture/showShortcutHints", true)},
            {"floatingOverlayStyle", config.get<std::string>("/capture/floatingOverlayStyle", "solid")},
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
            if (key == "overlayRenderer" && (!value.is_string() || !inSv({"auto", "dcomp", "software"}, value.get_ref<const std::string&>()))) return failJson("invalid overlayRenderer");
            if (key == "floatingOverlayStyle" && (!value.is_string() || !inSv({"solid", "frosted"}, value.get_ref<const std::string&>()))) return failJson("invalid floatingOverlayStyle");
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
                    "watermarkScale", "watermarkOpacity", "sizeUnit", "regionHistoryLimit",
                    "regionHistoryKey", "pinDoubleClickAction", "pinFoldThumbnailMode",
                    "pinZoomAnchorMode", "pinMiddleClickAction", "pinInteractionMode",
                    "pinToolbarTriggerMode", "pinBorderStyle", "pinGroupBarMode",
                    "afterSelectionAction", "elementDetectGranularity", "overlayRenderer", "floatingOverlayStyle", "reannotateClipboardPolicy", "toolbarOrder", "toolbarHidden"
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
            if (normalizedParams.contains("elementDetectGranularity") || normalizedParams.contains("afterSelectionAction")) {
                (void)tools3000::core::MicroGuideState::markGraduated("capture_first_run");
            }
            // 截图流程音效开关变更后立即热重载（音效目录缓存也要清空）
            tools3000::capture::reloadCaptureFeedbackSoundConfig();
            const bool shadowPatched = normalizedParams.contains("pinShowShadow");
            const bool borderPatched = normalizedParams.contains("pinShowBorder");
            const bool borderStylePatched = normalizedParams.contains("pinBorderStyle");
            if (shadowPatched || borderPatched || borderStylePatched || normalizedParams.contains("pinGroupBarMode") ||
                normalizedParams.contains("pinToolbarShowAnnotate") || normalizedParams.contains("pinToolbarShowOcr") ||
                normalizedParams.contains("pinToolbarShowTranslate") || normalizedParams.contains("pinToolbarTriggerMode") ||
                normalizedParams.contains("pinInteractionMode") || normalizedParams.contains("pinFoldThumbnailMode") ||
                normalizedParams.contains("pinFoldHoverPeek") || normalizedParams.contains("pinZoomAnchorMode") ||
                normalizedParams.contains("floatingOverlayStyle")) {
                runOnUiThread([shadowPatched, borderPatched, borderStylePatched]() {
                    PinWindow::syncGlobalVisualsFromConfig(shadowPatched, borderPatched, borderStylePatched);
                });
            }
            if (normalizedParams.contains("persistHistory")) {
                CaptureHistory::instance().setPersistEnabled(normalizedParams.at("persistHistory").get<bool>());
                CaptureHistory::instance().loadFromDiskIfNeeded();
            }
            if (normalizedParams.contains("restorePinsOnStartup")) {
                PinSessionStore::instance().onStartupRestoreSettingChanged(normalizedParams.at("restorePinsOnStartup").get<bool>());
            }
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

    mb.registerHandler("capture.hasImageSidecar", [](const nlohmann::json& params) -> nlohmann::json {
        const std::string p = params.value("path", std::string{});
        const bool ok = !p.empty() && tools3000::capture::MarkupSidecarStore::hasSidecarForImageFile(
            std::filesystem::path(tools3000::core::WinUtils::utf8ToWstring(p)));
        return {{"success", true}, {"hasSidecar", ok}};
    });

    tools3000::capture::MarkupSidecarStore::registerEditableLayersRpcHandlers();
    ctx.eventSubscriptions.push_back(
        bus.subscribe<tools3000::core::ClipboardImagesDeletedEvent>(
            [](const tools3000::core::ClipboardImagesDeletedEvent& ev) {
                tools3000::capture::MarkupSidecarStore::enqueueAsyncDeleteForImages(ev.imagePaths, ev.preloadedPngBytes);
            }));
}

} // namespace tools3000::capture
