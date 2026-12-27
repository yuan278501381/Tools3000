// ─────────────────────────────────────────────────────────────────────────────
// StudioExportWorker.cpp — 演播室多格式媒体导出短命子进程隔离实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/recorder/StudioExportWorker.h"
#include "common/CaptureWorkerCommon.h"
#include "core/logger/Logger.h"
#include "core/utils/TraceId.h"
#include "core/utils/WinUtils.h"

#include <nlohmann/json.hpp>

#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <filesystem>
#include <fstream>
#include <optional>
#include <sstream>
#include <thread>
#include <type_traits>
#include <vector>

namespace tools3000::capture {

namespace {

using json = nlohmann::json;

enum class ExportProgressState : int32_t {
    Running  = 0,
    DoneOk   = 1,
    DoneFail = 2,
    Canceled = 3,
};

struct ExportProgressPacket {
    double progress01 = 0.0;
    int32_t state = 0;
    int32_t errorBytes = 0; // DoneFail 时紧随本包之后的 UTF-8 错误摘要字节数（<= 1024）
};

template <typename T>
T safeJsonField(const json& obj, const char* key, const T& fallback) {
    if (!obj.is_object()) return fallback;
    const auto it = obj.find(key);
    if (it == obj.end() || it->is_null()) return fallback;
    try {
        T val = it->get<T>();
        if constexpr (std::is_floating_point_v<T>) {
            if (!std::isfinite(val)) return fallback;
        }
        return val;
    } catch (...) {
        return fallback;
    }
}

template <typename T>
bool safeJsonArrayElement(const json& arr, size_t idx, T& outVal) {
    if (!arr.is_array() || idx >= arr.size() || arr[idx].is_null()) return false;
    try {
        T val = arr[idx].get<T>();
        if constexpr (std::is_floating_point_v<T>) {
            if (!std::isfinite(val)) return false;
        }
        outVal = std::move(val);
        return true;
    } catch (...) {
        return false;
    }
}

json watermarkToJson(const WatermarkConfig& wm) {
    return json{
        {"enabled", wm.enabled},
        {"mode", static_cast<int>(wm.mode)},
        {"imagePathUtf8", wm.imagePathUtf8},
        {"textTemplate", wm.textTemplate},
        {"anchor", static_cast<int>(wm.anchor)},
        {"customNormX", wm.customNormX},
        {"customNormY", wm.customNormY},
        {"scale", wm.scale},
        {"opacity", wm.opacity},
        {"marginRatio", wm.marginRatio},
        {"policyForced", wm.policyForced},
    };
}

WatermarkConfig watermarkFromJson(const json& j) {
    WatermarkConfig wm{};
    if (!j.is_object()) return wm;
    wm.enabled = safeJsonField<bool>(j, "enabled", wm.enabled);
    wm.mode = static_cast<WatermarkMode>(safeJsonField<int>(j, "mode", static_cast<int>(wm.mode)));
    wm.imagePathUtf8 = safeJsonField<std::string>(j, "imagePathUtf8", wm.imagePathUtf8);
    wm.textTemplate = safeJsonField<std::string>(j, "textTemplate", wm.textTemplate);
    wm.anchor = static_cast<WatermarkAnchor>(safeJsonField<int>(j, "anchor", static_cast<int>(wm.anchor)));
    wm.customNormX = safeJsonField<float>(j, "customNormX", wm.customNormX);
    wm.customNormY = safeJsonField<float>(j, "customNormY", wm.customNormY);
    wm.scale = safeJsonField<float>(j, "scale", wm.scale);
    wm.opacity = safeJsonField<float>(j, "opacity", wm.opacity);
    wm.marginRatio = safeJsonField<float>(j, "marginRatio", wm.marginRatio);
    wm.policyForced = safeJsonField<bool>(j, "policyForced", wm.policyForced);
    return wm;
}

std::filesystem::path createTempJobFilePath() {
    std::error_code ec;
    std::filesystem::path tempDir = std::filesystem::temp_directory_path(ec);
    if (ec || tempDir.empty()) {
        tempDir = tools3000::core::WinUtils::getAppDataDirectory() / L"temp";
        std::filesystem::create_directories(tempDir, ec);
    }
    return tempDir / (L"tools3000_studio_export_" + worker::makeUniqueSessionSuffix() + L".json");
}

} // namespace

nlohmann::json studioExportOptionsToJson(const StudioExportOptions& opts) {
    return json{
        {"format", static_cast<int>(opts.format)},
        {"resolution", static_cast<int>(opts.resolution)},
        {"fps", opts.fps},
        {"quality", static_cast<int>(opts.quality)},
        {"baseBitrateMbps", opts.baseBitrateMbps},
        {"gifShowProgressBar", opts.gifShowProgressBar},
        {"gifLoopCount", opts.gifLoopCount},
    };
}

void studioExportOptionsFromJson(const nlohmann::json& j, StudioExportOptions& outOpts) {
    outOpts = {};
    if (!j.is_object()) return;
    outOpts.format = static_cast<StudioExportFormat>(
        safeJsonField<int>(j, "format", static_cast<int>(outOpts.format)));
    outOpts.resolution = static_cast<StudioExportResolution>(
        safeJsonField<int>(j, "resolution", static_cast<int>(outOpts.resolution)));
    outOpts.fps = safeJsonField<int>(j, "fps", outOpts.fps);
    outOpts.quality = static_cast<StudioExportQuality>(
        safeJsonField<int>(j, "quality", static_cast<int>(outOpts.quality)));
    outOpts.baseBitrateMbps = safeJsonField<int>(j, "baseBitrateMbps", outOpts.baseBitrateMbps);
    outOpts.gifShowProgressBar = safeJsonField<bool>(j, "gifShowProgressBar", outOpts.gifShowProgressBar);
    outOpts.gifLoopCount = safeJsonField<int>(j, "gifLoopCount", outOpts.gifLoopCount);
}

nlohmann::json studioRenderConfigToJson(const StudioRenderConfig& c) {
    return json{
        {"autoZoomEnabled", c.autoZoomEnabled},
        {"zoomMode", static_cast<int>(c.zoomMode)},
        {"typingAutoZoom", c.typingAutoZoom},
        {"defaultZoomFactor", c.defaultZoomFactor},
        {"zoomPacing", c.zoomPacing},
        {"autoZoomSensitivity", c.autoZoomSensitivity},
        {"focusSpotlightDim", c.focusSpotlightDim},
        {"lockCameraWhileZoomed", c.lockCameraWhileZoomed},
        {"motionBlurEnabled", c.motionBlurEnabled},
        {"smoothCursorEnabled", c.smoothCursorEnabled},
        {"cursorScale", c.cursorScale},
        {"cursorHighlightHalo", c.cursorHighlightHalo},
        {"showClickRipple", c.showClickRipple},
        {"clickEffectStyle", static_cast<int>(c.clickEffectStyle)},
        {"autoFrameEnabled", c.autoFrameEnabled},
        {"aspectRatio", static_cast<int>(c.aspectRatio)},
        {"backgroundTheme", static_cast<int>(c.backgroundTheme)},
        {"backgroundPresetKey", c.backgroundPresetKey},
        {"customBackgroundPath", c.customBackgroundPath},
        {"paddingRatio", c.paddingRatio},
        {"insetBorderWidth", c.insetBorderWidth},
        {"insetBorderColorHex", c.insetBorderColorHex},
        {"backgroundBlur", c.backgroundBlur},
        {"cornerRadius", c.cornerRadius},
        {"shadowIntensity", c.shadowIntensity},
        {"autoCaptionsEnabled", c.autoCaptionsEnabled},
        {"exportSrtSidecar", c.exportSrtSidecar},
        {"watermark", watermarkToJson(c.watermark)},
    };
}

void studioRenderConfigFromJson(const nlohmann::json& c, StudioRenderConfig& dst) {
    dst = {};
    if (!c.is_object()) return;
    dst.autoZoomEnabled = safeJsonField<bool>(c, "autoZoomEnabled", dst.autoZoomEnabled);
    dst.zoomMode = static_cast<StudioZoomMode>(safeJsonField<int>(c, "zoomMode", static_cast<int>(dst.zoomMode)));
    dst.typingAutoZoom = safeJsonField<bool>(c, "typingAutoZoom", dst.typingAutoZoom);
    dst.defaultZoomFactor = safeJsonField<float>(c, "defaultZoomFactor", dst.defaultZoomFactor);
    dst.zoomPacing = safeJsonField<float>(c, "zoomPacing", dst.zoomPacing);
    dst.autoZoomSensitivity = safeJsonField<float>(c, "autoZoomSensitivity", dst.autoZoomSensitivity);
    dst.focusSpotlightDim = safeJsonField<float>(c, "focusSpotlightDim", dst.focusSpotlightDim);
    dst.lockCameraWhileZoomed = safeJsonField<bool>(c, "lockCameraWhileZoomed", dst.lockCameraWhileZoomed);
    dst.motionBlurEnabled = safeJsonField<bool>(c, "motionBlurEnabled", dst.motionBlurEnabled);
    dst.smoothCursorEnabled = safeJsonField<bool>(c, "smoothCursorEnabled", dst.smoothCursorEnabled);
    dst.cursorScale = safeJsonField<float>(c, "cursorScale", dst.cursorScale);
    dst.cursorHighlightHalo = safeJsonField<bool>(c, "cursorHighlightHalo", dst.cursorHighlightHalo);
    dst.showClickRipple = safeJsonField<bool>(c, "showClickRipple", dst.showClickRipple);
    dst.clickEffectStyle = static_cast<StudioClickEffectStyle>(
        safeJsonField<int>(c, "clickEffectStyle", static_cast<int>(dst.clickEffectStyle)));
    dst.autoFrameEnabled = safeJsonField<bool>(c, "autoFrameEnabled", dst.autoFrameEnabled);
    dst.aspectRatio = static_cast<StudioAspectRatio>(
        safeJsonField<int>(c, "aspectRatio", static_cast<int>(dst.aspectRatio)));
    dst.backgroundTheme = static_cast<BeautyBackgroundType>(
        safeJsonField<int>(c, "backgroundTheme", static_cast<int>(dst.backgroundTheme)));
    dst.backgroundPresetKey = safeJsonField<std::string>(c, "backgroundPresetKey", dst.backgroundPresetKey);
    dst.customBackgroundPath = safeJsonField<std::string>(c, "customBackgroundPath", dst.customBackgroundPath);
    dst.paddingRatio = safeJsonField<float>(c, "paddingRatio", dst.paddingRatio);
    dst.insetBorderWidth = safeJsonField<float>(c, "insetBorderWidth", dst.insetBorderWidth);
    dst.insetBorderColorHex = safeJsonField<std::string>(c, "insetBorderColorHex", dst.insetBorderColorHex);
    dst.backgroundBlur = safeJsonField<float>(c, "backgroundBlur", dst.backgroundBlur);
    dst.cornerRadius = safeJsonField<float>(c, "cornerRadius", dst.cornerRadius);
    dst.shadowIntensity = safeJsonField<float>(c, "shadowIntensity", dst.shadowIntensity);
    dst.autoCaptionsEnabled = safeJsonField<bool>(c, "autoCaptionsEnabled", dst.autoCaptionsEnabled);
    dst.exportSrtSidecar = safeJsonField<bool>(c, "exportSrtSidecar", dst.exportSrtSidecar);
    if (const auto wIt = c.find("watermark"); wIt != c.end()) {
        dst.watermark = watermarkFromJson(*wIt);
    }
}

nlohmann::json studioTimelineToJson(const StudioTimelineData& t) {
    json cursorArr = json::array();
    for (const auto& s : t.cursorSamples) {
        cursorArr.push_back(json::array({s.ptsMs, s.x, s.y, static_cast<int>(s.kind), s.leftDown ? 1 : 0, s.rightDown ? 1 : 0}));
    }
    json clickArr = json::array();
    for (const auto& e : t.clickEvents) {
        clickArr.push_back(json::array({e.ptsMs, e.x, e.y, e.isRight ? 1 : 0}));
    }
    json focusArr = json::array();
    for (const auto& e : t.focusEvents) {
        focusArr.push_back(json::array({e.ptsMs, e.x, e.y}));
    }
    json winArr = json::array();
    for (const auto& e : t.windowEvents) {
        winArr.push_back(json::array({e.ptsMs, e.windowId, e.x, e.y, e.w, e.h}));
    }
    json capArr = json::array();
    for (const auto& e : t.captions) {
        capArr.push_back(json{{"startMs", e.startMs}, {"endMs", e.endMs}, {"text", e.text}});
    }
    json zoomArr = json::array();
    for (const auto& e : t.zoomSegments) {
        zoomArr.push_back(json{
            {"startMs", e.startMs}, {"endMs", e.endMs},
            {"focusX", e.focusX}, {"focusY", e.focusY},
            {"targetZoom", e.targetZoom}, {"enabled", e.enabled},
            {"manualInserted", e.manualInserted},
        });
    }
    json cutArr = json::array();
    for (const auto& e : t.cutSegments) {
        cutArr.push_back(json{
            {"startMs", e.startMs}, {"endMs", e.endMs},
            {"speedFactor", e.speedFactor}, {"enabled", e.enabled},
        });
    }
    json annArr = json::array();
    for (const auto& e : t.annotations) {
        annArr.push_back(json{
            {"kind", static_cast<int>(e.kind)},
            {"startMs", e.startMs}, {"endMs", e.endMs},
            {"x0", e.x0}, {"y0", e.y0}, {"x1", e.x1}, {"y1", e.y1},
            {"colorHex", e.colorHex}, {"text", e.text},
            {"strokeWidth", e.strokeWidth}, {"enabled", e.enabled},
            {"customStepText", e.customStepText},
        });
    }

    return json{
        {"regionX", t.regionX},
        {"regionY", t.regionY},
        {"sourceWidth", t.sourceWidth},
        {"sourceHeight", t.sourceHeight},
        {"fps", t.fps},
        {"durationMs", t.durationMs},
        {"cursorSamples", std::move(cursorArr)},
        {"clickEvents", std::move(clickArr)},
        {"focusEvents", std::move(focusArr)},
        {"windowEvents", std::move(winArr)},
        {"captions", std::move(capArr)},
        {"zoomSegments", std::move(zoomArr)},
        {"cutSegments", std::move(cutArr)},
        {"annotations", std::move(annArr)},
    };
}

void studioTimelineFromJson(const nlohmann::json& t, StudioTimelineData& dst) {
    dst = {};
    if (!t.is_object()) return;
    dst.regionX = safeJsonField<int>(t, "regionX", dst.regionX);
    dst.regionY = safeJsonField<int>(t, "regionY", dst.regionY);
    dst.sourceWidth = safeJsonField<int>(t, "sourceWidth", dst.sourceWidth);
    dst.sourceHeight = safeJsonField<int>(t, "sourceHeight", dst.sourceHeight);
    dst.fps = safeJsonField<int>(t, "fps", dst.fps);
    dst.durationMs = safeJsonField<int64_t>(t, "durationMs", dst.durationMs);

    if (const auto arr = t.find("cursorSamples"); arr != t.end() && arr->is_array()) {
        dst.cursorSamples.reserve(arr->size());
        for (const auto& row : *arr) {
            if (!row.is_array() || row.size() < 6) continue;
            StudioCursorSample s{};
            int kindInt = 0;
            int leftInt = 0;
            int rightInt = 0;
            if (!safeJsonArrayElement(row, 0, s.ptsMs) ||
                !safeJsonArrayElement(row, 1, s.x) ||
                !safeJsonArrayElement(row, 2, s.y) ||
                !safeJsonArrayElement(row, 3, kindInt) ||
                !safeJsonArrayElement(row, 4, leftInt) ||
                !safeJsonArrayElement(row, 5, rightInt)) {
                continue;
            }
            s.kind = static_cast<StudioCursorKind>(kindInt);
            s.leftDown = leftInt != 0;
            s.rightDown = rightInt != 0;
            dst.cursorSamples.push_back(s);
        }
    }
    if (const auto arr = t.find("clickEvents"); arr != t.end() && arr->is_array()) {
        dst.clickEvents.reserve(arr->size());
        for (const auto& row : *arr) {
            if (!row.is_array() || row.size() < 4) continue;
            int64_t ptsMs = 0;
            float x = 0.0f;
            float y = 0.0f;
            int isRight = 0;
            if (!safeJsonArrayElement(row, 0, ptsMs) ||
                !safeJsonArrayElement(row, 1, x) ||
                !safeJsonArrayElement(row, 2, y) ||
                !safeJsonArrayElement(row, 3, isRight)) {
                continue;
            }
            dst.clickEvents.push_back({ptsMs, x, y, isRight != 0});
        }
    }
    if (const auto arr = t.find("focusEvents"); arr != t.end() && arr->is_array()) {
        dst.focusEvents.reserve(arr->size());
        for (const auto& row : *arr) {
            if (!row.is_array() || row.size() < 3) continue;
            int64_t ptsMs = 0;
            float x = 0.0f;
            float y = 0.0f;
            if (!safeJsonArrayElement(row, 0, ptsMs) ||
                !safeJsonArrayElement(row, 1, x) ||
                !safeJsonArrayElement(row, 2, y)) {
                continue;
            }
            dst.focusEvents.push_back({ptsMs, x, y});
        }
    }
    if (const auto arr = t.find("windowEvents"); arr != t.end() && arr->is_array()) {
        dst.windowEvents.reserve(arr->size());
        for (const auto& row : *arr) {
            if (!row.is_array() || row.size() < 6) continue;
            int64_t ptsMs = 0;
            uint64_t winId = 0;
            float x = 0.0f;
            float y = 0.0f;
            float w = 0.0f;
            float h = 0.0f;
            if (!safeJsonArrayElement(row, 0, ptsMs) ||
                !safeJsonArrayElement(row, 1, winId) ||
                !safeJsonArrayElement(row, 2, x) ||
                !safeJsonArrayElement(row, 3, y) ||
                !safeJsonArrayElement(row, 4, w) ||
                !safeJsonArrayElement(row, 5, h)) {
                continue;
            }
            dst.windowEvents.push_back({ptsMs, winId, x, y, w, h});
        }
    }
    if (const auto arr = t.find("captions"); arr != t.end() && arr->is_array()) {
        dst.captions.reserve(arr->size());
        for (const auto& obj : *arr) {
            if (!obj.is_object()) continue;
            dst.captions.push_back({
                safeJsonField<int64_t>(obj, "startMs", 0),
                safeJsonField<int64_t>(obj, "endMs", 0),
                safeJsonField<std::string>(obj, "text", {}),
            });
        }
    }
    if (const auto arr = t.find("zoomSegments"); arr != t.end() && arr->is_array()) {
        dst.zoomSegments.reserve(arr->size());
        for (const auto& obj : *arr) {
            if (!obj.is_object()) continue;
            StudioZoomSegment z{};
            z.startMs = safeJsonField<int64_t>(obj, "startMs", z.startMs);
            z.endMs = safeJsonField<int64_t>(obj, "endMs", z.endMs);
            z.focusX = safeJsonField<float>(obj, "focusX", z.focusX);
            z.focusY = safeJsonField<float>(obj, "focusY", z.focusY);
            z.targetZoom = safeJsonField<float>(obj, "targetZoom", z.targetZoom);
            z.enabled = safeJsonField<bool>(obj, "enabled", z.enabled);
            z.manualInserted = safeJsonField<bool>(obj, "manualInserted", z.manualInserted);
            dst.zoomSegments.push_back(z);
        }
    }
    if (const auto arr = t.find("cutSegments"); arr != t.end() && arr->is_array()) {
        dst.cutSegments.reserve(arr->size());
        for (const auto& obj : *arr) {
            if (!obj.is_object()) continue;
            StudioCutSegment cs{};
            cs.startMs = safeJsonField<int64_t>(obj, "startMs", cs.startMs);
            cs.endMs = safeJsonField<int64_t>(obj, "endMs", cs.endMs);
            cs.speedFactor = safeJsonField<float>(obj, "speedFactor", cs.speedFactor);
            cs.enabled = safeJsonField<bool>(obj, "enabled", cs.enabled);
            dst.cutSegments.push_back(cs);
        }
    }
    if (const auto arr = t.find("annotations"); arr != t.end() && arr->is_array()) {
        dst.annotations.reserve(arr->size());
        for (const auto& obj : *arr) {
            if (!obj.is_object()) continue;
            StudioAnnotationItem a{};
            a.kind = static_cast<StudioAnnotationKind>(
                safeJsonField<int>(obj, "kind", static_cast<int>(a.kind)));
            a.startMs = safeJsonField<int64_t>(obj, "startMs", a.startMs);
            a.endMs = safeJsonField<int64_t>(obj, "endMs", a.endMs);
            a.x0 = safeJsonField<float>(obj, "x0", a.x0);
            a.y0 = safeJsonField<float>(obj, "y0", a.y0);
            a.x1 = safeJsonField<float>(obj, "x1", a.x1);
            a.y1 = safeJsonField<float>(obj, "y1", a.y1);
            a.colorHex = safeJsonField<std::string>(obj, "colorHex", a.colorHex);
            a.text = safeJsonField<std::string>(obj, "text", a.text);
            a.strokeWidth = safeJsonField<float>(obj, "strokeWidth", a.strokeWidth);
            a.enabled = safeJsonField<bool>(obj, "enabled", a.enabled);
            a.customStepText = safeJsonField<bool>(obj, "customStepText", a.customStepText);
            dst.annotations.push_back(std::move(a));
        }
    }
}

nlohmann::json studioClipsToJson(const std::vector<StudioVideoClip>& clips) {
    json arr = json::array();
    for (const auto& c : clips) {
        arr.push_back(json{
            {"srcStartMs", c.srcStartMs},
            {"srcEndMs", c.srcEndMs},
            {"speed", c.speed},
        });
    }
    return arr;
}

void studioClipsFromJson(const nlohmann::json& j, std::vector<StudioVideoClip>& outClips) {
    outClips.clear();
    if (!j.is_array()) return;
    outClips.reserve(j.size());
    for (const auto& obj : j) {
        if (!obj.is_object()) continue;
        StudioVideoClip clip{};
        clip.srcStartMs = safeJsonField<int64_t>(obj, "srcStartMs", -1);
        clip.srcEndMs = safeJsonField<int64_t>(obj, "srcEndMs", -1);
        const float rawSpeed = safeJsonField<float>(obj, "speed", 1.0f);
        clip.speed = (std::isfinite(rawSpeed) && rawSpeed > 0.05f)
            ? std::clamp(rawSpeed, 0.25f, 4.0f)
            : 1.0f;
        if (clip.srcStartMs < 0 || clip.srcEndMs <= clip.srcStartMs) {
            continue;
        }
        outClips.push_back(clip);
    }
}

std::string serializeStudioExportJobJson(const StudioExportJobPayload& job) {
    json j;
    j["schemaVersion"] = 1;
    j["rawInputPathUtf8"] = job.rawInputPathUtf8;
    j["finalOutputPathUtf8"] = job.finalOutputPathUtf8;
    j["traceId"] = job.traceId;
    j["exportOpts"] = studioExportOptionsToJson(job.exportOpts);
    j["config"] = studioRenderConfigToJson(job.config);
    j["timeline"] = studioTimelineToJson(job.timeline);
    return j.dump(-1, ' ', false, nlohmann::json::error_handler_t::replace);
}

bool deserializeStudioExportJobJson(const std::string& jsonText, StudioExportJobPayload& outJob) {
    outJob = {};
    json j = json::parse(jsonText, nullptr, false);
    if (j.is_discarded() || !j.is_object()) {
        return false;
    }

    outJob.rawInputPathUtf8 = safeJsonField<std::string>(j, "rawInputPathUtf8", {});
    outJob.finalOutputPathUtf8 = safeJsonField<std::string>(j, "finalOutputPathUtf8", {});
    outJob.traceId = safeJsonField<std::string>(j, "traceId", {});
    if (outJob.rawInputPathUtf8.empty() || outJob.finalOutputPathUtf8.empty()) {
        return false;
    }

    if (const auto it = j.find("exportOpts"); it != j.end() && it->is_object()) {
        studioExportOptionsFromJson(*it, outJob.exportOpts);
    }
    if (const auto it = j.find("config"); it != j.end() && it->is_object()) {
        studioRenderConfigFromJson(*it, outJob.config);
    }
    if (const auto it = j.find("timeline"); it != j.end() && it->is_object()) {
        studioTimelineFromJson(*it, outJob.timeline);
    }

    return true;
}

StudioExportWorkerOutcome exportStudioMediaOutOfProcess(
    const std::string& rawInputPathUtf8,
    const std::string& finalOutputPathUtf8,
    const StudioTimelineData& timeline,
    const StudioRenderConfig& config,
    const StudioExportOptions& exportOpts,
    const std::function<void(double progress01)>& onProgress,
    const std::atomic<bool>* cancelFlag,
    const std::filesystem::path& workerExeOverride) {
    StudioExportWorkerOutcome outcome{};
    if (worker::isRunningInsideWorkerProcess() || worker::envFlagEnabled(L"TOOLS3000_STUDIO_EXPORT_INPROC")) {
        return outcome;
    }

    const std::filesystem::path exePath = worker::resolveHostWorkerExecutablePath(workerExeOverride);
    if (exePath.empty()) {
        return outcome;
    }

    StudioExportJobPayload job{};
    job.rawInputPathUtf8 = rawInputPathUtf8;
    job.finalOutputPathUtf8 = finalOutputPathUtf8;
    job.traceId = tools3000::core::TraceId::current();
    job.timeline = timeline;
    job.config = config;
    job.exportOpts = exportOpts;

    const std::filesystem::path jobFilePath = createTempJobFilePath();
    struct TempFileCleanup {
        std::filesystem::path path;
        ~TempFileCleanup() {
            std::error_code ec;
            if (!path.empty()) std::filesystem::remove(path, ec);
        }
    } tempGuard{jobFilePath};

    {
        const std::string payload = serializeStudioExportJobJson(job);
        std::ofstream ofs(jobFilePath, std::ios::binary | std::ios::trunc);
        if (!ofs) {
            return outcome;
        }
        ofs.write(payload.data(), static_cast<std::streamsize>(payload.size()));
        ofs.flush();
        if (!ofs) {
            return outcome;
        }
    }

    const std::wstring pipeName = worker::makeLocalPipeName(L"StudioExport");
    const std::wstring cancelEvtName = worker::makeLocalObjectName(L"StudioCancel");

    worker::ScopedHandle pipeServer(CreateNamedPipeW(
        pipeName.c_str(),
        PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
        1,
        worker::Constants::kPipeBufferBytes,
        worker::Constants::kPipeBufferBytes,
        0,
        nullptr));
    worker::ScopedHandle cancelEvent(CreateEventW(nullptr, TRUE, FALSE, cancelEvtName.c_str()));
    if (!pipeServer || !cancelEvent) {
        return outcome;
    }

    const std::vector<std::wstring> args = {
        std::wstring(worker::Constants::kFlagWorkerMode) + worker::Constants::kModeStudioExport,
        std::wstring(worker::Constants::kFlagJobFile) + jobFilePath.wstring(),
        std::wstring(worker::Constants::kFlagPipeName) + pipeName,
        std::wstring(worker::Constants::kFlagCancelEvent) + cancelEvtName,
        std::wstring(worker::Constants::kFlagParentPid) + std::to_wstring(GetCurrentProcessId()),
    };

    worker::ScopedHandle childProc;
    DWORD childPid = 0;
    if (!worker::launchHiddenWorkerProcess(exePath, args, childProc, &childPid)) {
        LOG_WARN("StudioExportWorker: failed to spawn isolated export worker (err={})", GetLastError());
        return outcome;
    }

    if (!worker::waitForPipeClientWithTimeout(
            pipeServer.get(),
            childProc.get(),
            worker::Constants::kPipeConnectTimeoutMs)) {
        LOG_WARN("StudioExportWorker: timed out waiting for export worker pipe handshake (pid={})", childPid);
        TerminateProcess(childProc.get(), 1);
        return outcome;
    }

    outcome.handledOutOfProcess = true;
    LOG_INFO("StudioExportWorker: isolated export worker connected (pid={}, format={})",
             childPid, static_cast<int>(exportOpts.format));

    // 取消标志同步监听线程：每 35ms 映射宿主 cancelFlag -> 命名取消事件
    std::atomic<bool> stopCancelRelay{false};
    std::thread cancelRelay;
    if (cancelFlag != nullptr) {
        cancelRelay = std::thread([cancelFlag, &stopCancelRelay, evt = cancelEvent.get()]() {
            while (!stopCancelRelay.load(std::memory_order_acquire)) {
                if (cancelFlag->load(std::memory_order_acquire)) {
                    SetEvent(evt);
                    break;
                }
                Sleep(35);
            }
        });
    }

    bool sawTerminalPacket = false;
    while (true) {
        ExportProgressPacket pkt{};
        if (!worker::readPod(pipeServer.get(), pkt, /*overlapped=*/true)) {
            break;
        }
        if (onProgress) {
            onProgress(std::clamp(pkt.progress01, 0.0, 1.0));
        }
        const auto st = static_cast<ExportProgressState>(pkt.state);
        if (st == ExportProgressState::DoneOk) {
            outcome.succeeded = true;
            sawTerminalPacket = true;
            break;
        }
        if (st == ExportProgressState::DoneFail || st == ExportProgressState::Canceled) {
            outcome.succeeded = false;
            if (st == ExportProgressState::DoneFail && pkt.errorBytes > 0 && pkt.errorBytes <= 1024) {
                std::string errBuf(static_cast<size_t>(pkt.errorBytes), '\0');
                if (worker::readExact(pipeServer.get(), errBuf.data(), static_cast<DWORD>(pkt.errorBytes), /*overlapped=*/true)) {
                    outcome.errorDetail = std::move(errBuf);
                }
            }
            sawTerminalPacket = true;
            break;
        }
    }

    stopCancelRelay.store(true, std::memory_order_release);
    if (cancelRelay.joinable()) {
        cancelRelay.join();
    }

    DisconnectNamedPipe(pipeServer.get());
    pipeServer.reset();

    if (WaitForSingleObject(childProc.get(), worker::Constants::kWorkerGracefulExitWaitMs) == WAIT_TIMEOUT) {
        TerminateProcess(childProc.get(), 1);
        WaitForSingleObject(childProc.get(), 1000);
    }
    if (!sawTerminalPacket) {
        DWORD exitCode = 1;
        if (GetExitCodeProcess(childProc.get(), &exitCode) && exitCode == 0) {
            outcome.succeeded = true;
        } else if (outcome.errorDetail.empty()) {
            outcome.errorDetail = "worker_exited_unexpectedly(code=" + std::to_string(exitCode) + ")";
        }
    }
    if (!outcome.succeeded && (!cancelFlag || !cancelFlag->load(std::memory_order_acquire))) {
        LOG_WARN("StudioExportWorker: export failed (pid={}, format={}, res={}, fps={}, quality={}, detail={})",
                 childPid,
                 static_cast<int>(exportOpts.format),
                 static_cast<int>(exportOpts.resolution),
                 exportOpts.fps,
                 static_cast<int>(exportOpts.quality),
                 outcome.errorDetail.empty() ? "unknown" : outcome.errorDetail);
    }
    return outcome;
}

int runStudioExportWorkerProcess(int argc, const wchar_t* const* argv) {
    const std::wstring jobPathW = worker::findCliOptionValue(argc, argv, worker::Constants::kFlagJobFile);
    const std::wstring pipeName = worker::findCliOptionValue(argc, argv, worker::Constants::kFlagPipeName);
    const std::wstring cancelEvtName = worker::findCliOptionValue(argc, argv, worker::Constants::kFlagCancelEvent);
    const std::wstring parentPidStr = worker::findCliOptionValue(argc, argv, worker::Constants::kFlagParentPid);
    const DWORD parentPid = parentPidStr.empty() ? 0u : static_cast<DWORD>(std::wcstoul(parentPidStr.c_str(), nullptr, 10));
    if (jobPathW.empty() || pipeName.empty()) {
        return 2;
    }

    std::atomic<bool> cancelFlag{false};
    worker::ParentProcessWatchdog watchdog(parentPid, [&cancelFlag]() {
        cancelFlag.store(true, std::memory_order_release);
    });

    worker::ScopedHandle pipe = worker::connectPipeClientWithRetry(pipeName, worker::Constants::kPipeConnectTimeoutMs);
    if (!pipe) {
        return 3;
    }

    worker::ScopedHandle cancelEvent;
    std::atomic<bool> stopCancelMonitor{false};
    std::thread cancelMonitor;
    if (!cancelEvtName.empty()) {
        cancelEvent.reset(OpenEventW(SYNCHRONIZE, FALSE, cancelEvtName.c_str()));
        if (cancelEvent) {
            cancelMonitor = std::thread([evt = cancelEvent.get(), &cancelFlag, &stopCancelMonitor]() {
                while (!stopCancelMonitor.load(std::memory_order_acquire)) {
                    if (WaitForSingleObject(evt, 50) == WAIT_OBJECT_0) {
                        cancelFlag.store(true, std::memory_order_release);
                        break;
                    }
                }
            });
        }
    }

    auto sendPacket = [&pipe](double progress01, ExportProgressState st, const std::string& errDetail = {}) {
        const size_t clampedErrLen = (st == ExportProgressState::DoneFail)
            ? (std::min<size_t>)(errDetail.size(), 1024u)
            : 0u;
        ExportProgressPacket pkt{
            std::clamp(progress01, 0.0, 1.0),
            static_cast<int32_t>(st),
            static_cast<int32_t>(clampedErrLen)
        };
        if (worker::writePod(pipe.get(), pkt, /*overlapped=*/false) && clampedErrLen > 0) {
            worker::writeExact(pipe.get(), errDetail.data(), static_cast<DWORD>(clampedErrLen), /*overlapped=*/false);
        }
    };

    bool ok = false;
    std::string exportErrorDetail;
    {
        std::ifstream ifs(std::filesystem::path(jobPathW), std::ios::binary);
        std::ostringstream oss;
        if (ifs) {
            oss << ifs.rdbuf();
        }
        StudioExportJobPayload job{};
        if (deserializeStudioExportJobJson(oss.str(), job)) {
            std::optional<tools3000::core::TraceId::Scope> traceScope;
            if (!job.traceId.empty()) {
                traceScope.emplace(job.traceId);
            }
            double lastReported = -1.0;
            ok = StudioVideoCompositor::exportStudioMedia(
                job.rawInputPathUtf8,
                job.finalOutputPathUtf8,
                job.timeline,
                job.config,
                job.exportOpts,
                [&](double p) {
                    const double clamped = std::clamp(p, 0.0, 1.0);
                    if (clamped - lastReported >= 0.005 || clamped >= 0.999) {
                        lastReported = clamped;
                        sendPacket(clamped, ExportProgressState::Running);
                    }
                },
                &cancelFlag,
                &exportErrorDetail);
        } else {
            exportErrorDetail = "invalid_export_job_payload";
        }
    }

    stopCancelMonitor.store(true, std::memory_order_release);
    if (cancelMonitor.joinable()) {
        cancelMonitor.join();
    }

    const bool canceled = cancelFlag.load(std::memory_order_acquire);
    sendPacket(
        ok ? 1.0 : 0.0,
        canceled ? ExportProgressState::Canceled : (ok ? ExportProgressState::DoneOk : ExportProgressState::DoneFail),
        exportErrorDetail);
    FlushFileBuffers(pipe.get());
    pipe.reset();
    watchdog.stop();
    return (ok && !canceled) ? 0 : 1;
}

} // namespace tools3000::capture
