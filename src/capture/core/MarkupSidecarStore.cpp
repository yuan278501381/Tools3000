// ─────────────────────────────────────────────────────────────────────────────
// MarkupSidecarStore.cpp — 截图标注非破坏性矢量 Sidecar 持久层实现
// ─────────────────────────────────────────────────────────────────────────────

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "capture/core/MarkupSidecarStore.h"

#include "common/AtomicFile.h"
#include "core/config/ConfigManager.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <bcrypt.h>
#pragma comment(lib, "bcrypt.lib")

#include <opencv2/imgcodecs.hpp>
#include <opencv2/imgproc.hpp>

#include <algorithm>
#include <array>
#include <chrono>
#include <condition_variable>
#include <cstring>
#include <deque>
#include <fstream>
#include <mutex>
#include <thread>
#include <unordered_map>
#include <unordered_set>

namespace tools3000::capture {

namespace {

constexpr const wchar_t* kSidecarDirName = L"capture_sidecars";
constexpr const wchar_t* kJsonSuffix = L".t3kmark.json";
constexpr const wchar_t* kBasePngSuffix = L".base.png";
constexpr char kPixelHashMagic[11] = {'T', '3', 'K', '_', 'B', 'G', 'R', 'A', '_', 'V', '1'};

std::mutex g_sidecarMutex;
std::filesystem::path g_testStorageDirOverride;
size_t g_testMaxEntriesOverride = 0;
uint64_t g_testMaxBytesOverride = 0;

struct SidecarDeleteJob {
    std::vector<std::filesystem::path> imagePaths;
    std::vector<std::vector<uint8_t>> preloadedPngBytes;
};

std::mutex g_deleteWorkerMutex;
std::condition_variable_any g_deleteWorkerCv;
std::deque<SidecarDeleteJob> g_deleteQueue;
std::jthread g_deleteWorker;
bool g_deleteWorkerShuttingDown = false;

void runSidecarDeleteWorkerLoop(std::stop_token st) {
    for (;;) {
        SidecarDeleteJob job;
        {
            std::unique_lock<std::mutex> lock(g_deleteWorkerMutex);
            g_deleteWorkerCv.wait(lock, st, []() { return !g_deleteQueue.empty(); });
            if (g_deleteQueue.empty()) {
                if (st.stop_requested()) {
                    return;
                }
                continue;
            }
            job = std::move(g_deleteQueue.front());
            g_deleteQueue.pop_front();
        }

        for (const auto& bytes : job.preloadedPngBytes) {
            if (!bytes.empty()) {
                (void)MarkupSidecarStore::deleteSidecarForPngBytes(bytes);
            }
        }
        for (const auto& p : job.imagePaths) {
            if (!p.empty()) {
                (void)MarkupSidecarStore::deleteSidecarForImageFile(p);
            }
        }
    }
}

bool endsWithWide(std::wstring_view str, std::wstring_view suffix) noexcept {
    return str.size() > suffix.size() &&
           str.compare(str.size() - suffix.size(), suffix.size(), suffix) == 0;
}

struct BcryptAlgHandle {
    BCRYPT_ALG_HANDLE handle = nullptr;
    ~BcryptAlgHandle() {
        if (handle) {
            BCryptCloseAlgorithmProvider(handle, 0);
        }
    }
};

struct BcryptHashHandle {
    BCRYPT_HASH_HANDLE handle = nullptr;
    ~BcryptHashHandle() {
        if (handle) {
            BCryptDestroyHash(handle);
        }
    }
};

std::string bytesToLowerHex(const uint8_t* data, size_t len) {
    static constexpr char kHex[] = "0123456789abcdef";
    std::string out;
    out.resize(len * 2);
    for (size_t i = 0; i < len; ++i) {
        out[i * 2] = kHex[(data[i] >> 4) & 0x0Fu];
        out[i * 2 + 1] = kHex[data[i] & 0x0Fu];
    }
    return out;
}

bool normalizeToBgra8(const cv::Mat& src, cv::Mat& outBgra) {
    if (src.empty() || src.cols <= 0 || src.rows <= 0) {
        return false;
    }

    cv::Mat depth8 = src;
    if (src.depth() != CV_8U) {
        if (src.depth() == CV_16U) {
            src.convertTo(depth8, CV_8U, 1.0 / 256.0);
        } else {
            src.convertTo(depth8, CV_8U);
        }
    }

    if (depth8.channels() == 4) {
        outBgra = depth8.clone();
    } else if (depth8.channels() == 3) {
        cv::cvtColor(depth8, outBgra, cv::COLOR_BGR2BGRA);
    } else if (depth8.channels() == 1) {
        cv::cvtColor(depth8, outBgra, cv::COLOR_GRAY2BGRA);
    } else {
        return false;
    }

    if (outBgra.empty() || outBgra.type() != CV_8UC4) {
        return false;
    }

    // 规范化全透明像素 RGB = 0，消除不同编码器对 alpha==0 像素隐藏色彩值的漂移
    for (int y = 0; y < outBgra.rows; ++y) {
        auto* row = outBgra.ptr<cv::Vec4b>(y);
        for (int x = 0; x < outBgra.cols; ++x) {
            if (row[x][3] == 0) {
                row[x] = cv::Vec4b(0, 0, 0, 0);
            }
        }
    }
    return true;
}

bool isValidSha256Hex(const std::string& hex) noexcept {
    if (hex.size() != 64) return false;
    for (char c : hex) {
        const bool ok = (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f');
        if (!ok) return false;
    }
    return true;
}

std::filesystem::path resolveStorageDirectoryLocked() {
    if (!g_testStorageDirOverride.empty()) {
        return g_testStorageDirOverride;
    }
    return tools3000::core::WinUtils::getAppDataDirectory() / kSidecarDirName;
}

size_t resolveMaxEntriesLocked() noexcept {
    return (g_testMaxEntriesOverride > 0) ? g_testMaxEntriesOverride : MarkupSidecarStore::kDefaultMaxEntries;
}

uint64_t resolveMaxTotalBytesLocked() noexcept {
    return (g_testMaxBytesOverride > 0) ? g_testMaxBytesOverride : MarkupSidecarStore::kDefaultMaxTotalBytes;
}

nlohmann::json serializeColor(const MarkupColor& c) {
    return nlohmann::json::array({c.r, c.g, c.b, c.a});
}

MarkupColor deserializeColor(const nlohmann::json& j, const MarkupColor& fallback) {
    if (!j.is_array() || j.size() != 4) return fallback;
    try {
        const int r = std::clamp(j[0].get<int>(), 0, 255);
        const int g = std::clamp(j[1].get<int>(), 0, 255);
        const int b = std::clamp(j[2].get<int>(), 0, 255);
        const int a = std::clamp(j[3].get<int>(), 0, 255);
        return MarkupColor{
            static_cast<uint8_t>(r),
            static_cast<uint8_t>(g),
            static_cast<uint8_t>(b),
            static_cast<uint8_t>(a)};
    } catch (...) {
        return fallback;
    }
}

nlohmann::json serializePoint(const cv::Point& pt) {
    return nlohmann::json::array({pt.x, pt.y});
}

cv::Point deserializePoint(const nlohmann::json& j, const cv::Point& fallback = {0, 0}) {
    if (!j.is_array() || j.size() != 2) return fallback;
    try {
        return cv::Point(j[0].get<int>(), j[1].get<int>());
    } catch (...) {
        return fallback;
    }
}

nlohmann::json serializeRect(const cv::Rect& r) {
    return nlohmann::json::array({r.x, r.y, r.width, r.height});
}

cv::Rect deserializeRect(const nlohmann::json& j, const cv::Rect& fallback = {0, 0, 0, 0}) {
    if (!j.is_array() || j.size() != 4) return fallback;
    try {
        return cv::Rect(j[0].get<int>(), j[1].get<int>(), j[2].get<int>(), j[3].get<int>());
    } catch (...) {
        return fallback;
    }
}

nlohmann::json serializeElement(const MarkupElement& e) {
    nlohmann::json penPts = nlohmann::json::array();
    for (const auto& p : e.penPoints) {
        penPts.push_back(serializePoint(p));
    }
    nlohmann::json spans = nlohmann::json::array();
    for (const auto& r : e.textSpans) {
        spans.push_back(serializeRect(r));
    }
    nlohmann::json charBoxes = nlohmann::json::array();
    for (const auto& r : e.replaceCharBoxes) {
        charBoxes.push_back(serializeRect(r));
    }

    return nlohmann::json{
        {"id", e.id},
        {"tool", static_cast<int>(e.tool)},
        {"color", serializeColor(e.color)},
        {"thickness", e.thickness},
        {"lineStyle", static_cast<int>(e.lineStyle)},
        {"fill", e.fill},
        {"cornerRadius", e.cornerRadius},
        {"arrowStyle", static_cast<int>(e.arrowStyle)},
        {"smoothCurve", e.smoothCurve},
        {"isMultiPoint", e.isMultiPoint},
        {"hasCustomCaps", e.hasCustomCaps},
        {"startCap", static_cast<int>(e.startCap)},
        {"endCap", static_cast<int>(e.endCap)},
        {"startPt", serializePoint(e.startPt)},
        {"endPt", serializePoint(e.endPt)},
        {"rotationDeg", e.rotationDeg},
        {"penPoints", std::move(penPts)},
        {"textSpans", std::move(spans)},
        {"text", e.text},
        {"fontSize", e.fontSize},
        {"fontFamily", e.fontFamily},
        {"fontBold", e.fontBold},
        {"fontItalic", e.fontItalic},
        {"fontUnderline", e.fontUnderline},
        {"textAlign", static_cast<int>(e.textAlign)},
        {"textMaxWidth", e.textMaxWidth},
        {"hasCustomTextWidth", e.hasCustomTextWidth},
        {"customTextBoxHeight", e.customTextBoxHeight},
        {"textRenderSize", nlohmann::json::array({e.textRenderSize.width, e.textRenderSize.height})},
        {"textOutline", e.textOutline},
        {"textOutlineColor", serializeColor(e.textOutlineColor)},
        {"outlineThickness", e.outlineThickness},
        {"hasCustomOutline", e.hasCustomOutline},
        {"textBoxBorder", e.textBoxBorder},
        {"textBoxBorderColor", serializeColor(e.textBoxBorderColor)},
        {"textBoxBorderWidth", e.textBoxBorderWidth},
        {"textBoxBorderStyle", static_cast<int>(e.textBoxBorderStyle)},
        {"textBoxCornerRadius", e.textBoxCornerRadius},
        {"textBoxFill", e.textBoxFill},
        {"textBoxFillColor", serializeColor(e.textBoxFillColor)},
        {"textShadow", e.textShadow},
        {"isCurvedText", e.isCurvedText},
        {"curvedTextShowPath", e.curvedTextShowPath},
        {"curvedTextShowEndDots", e.curvedTextShowEndDots},
        {"curvedTextPathStyle", static_cast<int>(e.curvedTextPathStyle)},
        {"numberValue", e.numberValue},
        {"dpiScale", e.dpiScale},
        {"numberSizeScale", e.numberSizeScale},
        {"numberShape", static_cast<int>(e.numberShape)},
        {"numberFormat", static_cast<int>(e.numberFormat)},
        {"hideNumberLabel", e.hideNumberLabel},
        {"hasLeaderArrow", e.hasLeaderArrow},
        {"mosaicBlockSize", e.mosaicBlockSize},
        {"magnifierScale", e.magnifierScale},
        {"magnifierRadius", e.magnifierRadius},
        {"magnifierRadiusY", e.magnifierRadiusY},
        {"magnifierCalloutStyle", static_cast<int>(e.magnifierCalloutStyle)},
        {"spotlightDimAlpha", e.spotlightDimAlpha},
        {"spotlightEllipse", e.spotlightEllipse},
        {"spotlightShowBorder", e.spotlightShowBorder},
        {"watermarkText", e.watermarkText},
        {"watermarkOpacity", e.watermarkOpacity},
        {"watermarkAngle", e.watermarkAngle},
        {"watermarkSpacing", e.watermarkSpacing},
        {"inpaintRadius", e.inpaintRadius},
        {"isFreehandMask", e.isFreehandMask},
        {"replaceOriginalText", e.replaceOriginalText},
        {"replaceSourceRect", serializeRect(e.replaceSourceRect)},
        {"replaceCharBoxes", std::move(charBoxes)},
        {"replaceFontClass", e.replaceFontClass},
        {"replaceFontWeight", e.replaceFontWeight},
        {"replaceOffsetX", e.replaceOffsetX},
        {"replaceOffsetY", e.replaceOffsetY},
        {"replaceBgMode", e.replaceBgMode},
        {"replaceStyleInitialized", e.replaceStyleInitialized},
        {"replaceReflowRight", e.replaceReflowRight},
        {"replaceRightTailRect", serializeRect(e.replaceRightTailRect)}
    };
}

bool deserializeElement(const nlohmann::json& j, MarkupElement& out) {
    if (!j.is_object() || !j.contains("tool")) {
        return false;
    }
    try {
        const int toolRaw = j.at("tool").get<int>();
        if (toolRaw < static_cast<int>(MarkupTool::Rectangle) ||
            toolRaw > static_cast<int>(MarkupTool::Eraser)) {
            return false;
        }
        MarkupElement e{};
        e.tool = static_cast<MarkupTool>(toolRaw);
        e.id = j.value("id", static_cast<uint32_t>(0));
        if (j.contains("color")) e.color = deserializeColor(j["color"], MarkupColor::Red());
        e.thickness = j.value("thickness", 2.0f);
        e.lineStyle = static_cast<LineStyle>(std::clamp(j.value("lineStyle", 0), 0, static_cast<int>(LineStyle::Wavy)));
        e.fill = j.value("fill", false);
        e.cornerRadius = j.value("cornerRadius", 0.0f);
        e.arrowStyle = static_cast<ArrowStyle>(std::clamp(j.value("arrowStyle", static_cast<int>(ArrowStyle::Tech)), 0, static_cast<int>(ArrowStyle::SolidTapered)));
        e.smoothCurve = j.value("smoothCurve", false);
        e.isMultiPoint = j.value("isMultiPoint", false);
        e.hasCustomCaps = j.value("hasCustomCaps", false);
        e.startCap = static_cast<LineCapStyle>(std::clamp(j.value("startCap", 0), 0, static_cast<int>(LineCapStyle::BarStop)));
        e.endCap = static_cast<LineCapStyle>(std::clamp(j.value("endCap", static_cast<int>(LineCapStyle::StealthArrow)), 0, static_cast<int>(LineCapStyle::BarStop)));

        if (j.contains("startPt")) e.startPt = deserializePoint(j["startPt"]);
        if (j.contains("endPt")) e.endPt = deserializePoint(j["endPt"]);
        e.rotationDeg = j.value("rotationDeg", 0.0f);

        if (j.contains("penPoints") && j["penPoints"].is_array()) {
            e.penPoints.reserve(j["penPoints"].size());
            for (const auto& pt : j["penPoints"]) {
                e.penPoints.push_back(deserializePoint(pt));
            }
        }
        if (j.contains("textSpans") && j["textSpans"].is_array()) {
            e.textSpans.reserve(j["textSpans"].size());
            for (const auto& sp : j["textSpans"]) {
                e.textSpans.push_back(deserializeRect(sp));
            }
        }

        e.text = j.value("text", std::string{});
        e.fontSize = j.value("fontSize", 16.0f);
        e.fontFamily = j.value("fontFamily", std::string{});
        e.fontBold = j.value("fontBold", true);
        e.fontItalic = j.value("fontItalic", false);
        e.fontUnderline = j.value("fontUnderline", false);
        e.textAlign = static_cast<TextAlign>(std::clamp(j.value("textAlign", 0), 0, static_cast<int>(TextAlign::Right)));
        e.textMaxWidth = j.value("textMaxWidth", 0.0f);
        e.hasCustomTextWidth = j.value("hasCustomTextWidth", false);
        e.customTextBoxHeight = j.value("customTextBoxHeight", 0.0f);
        if (j.contains("textRenderSize") && j["textRenderSize"].is_array() && j["textRenderSize"].size() == 2) {
            e.textRenderSize = cv::Size(j["textRenderSize"][0].get<int>(), j["textRenderSize"][1].get<int>());
        }
        e.textOutline = j.value("textOutline", false);
        if (j.contains("textOutlineColor")) e.textOutlineColor = deserializeColor(j["textOutlineColor"], MarkupColor::Auto());
        e.outlineThickness = j.value("outlineThickness", 2.0f);
        e.hasCustomOutline = j.value("hasCustomOutline", false);
        e.textBoxBorder = j.value("textBoxBorder", false);
        if (j.contains("textBoxBorderColor")) e.textBoxBorderColor = deserializeColor(j["textBoxBorderColor"], MarkupColor::Red());
        e.textBoxBorderWidth = j.value("textBoxBorderWidth", 2.0f);
        e.textBoxBorderStyle = static_cast<LineStyle>(std::clamp(j.value("textBoxBorderStyle", 0), 0, static_cast<int>(LineStyle::Wavy)));
        e.textBoxCornerRadius = j.value("textBoxCornerRadius", 6.0f);
        e.textBoxFill = j.value("textBoxFill", false);
        if (j.contains("textBoxFillColor")) e.textBoxFillColor = deserializeColor(j["textBoxFillColor"], MarkupColor::White());
        e.textShadow = j.value("textShadow", false);
        e.isCurvedText = j.value("isCurvedText", false);
        e.curvedTextShowPath = j.value("curvedTextShowPath", true);
        e.curvedTextShowEndDots = j.value("curvedTextShowEndDots", true);
        e.curvedTextPathStyle = static_cast<LineStyle>(std::clamp(j.value("curvedTextPathStyle", static_cast<int>(LineStyle::DashDot)), 0, static_cast<int>(LineStyle::Wavy)));

        e.numberValue = j.value("numberValue", 0);
        e.dpiScale = j.value("dpiScale", 1.0f);
        e.numberSizeScale = j.value("numberSizeScale", 0.0f);
        e.numberShape = static_cast<NumberBadgeShape>(std::clamp(j.value("numberShape", 0), 0, static_cast<int>(NumberBadgeShape::RoundedSquare)));
        e.numberFormat = static_cast<NumberFormat>(std::clamp(j.value("numberFormat", 0), 0, static_cast<int>(NumberFormat::COUNT) - 1));
        e.hideNumberLabel = j.value("hideNumberLabel", false);
        e.hasLeaderArrow = j.value("hasLeaderArrow", false);

        e.mosaicBlockSize = j.value("mosaicBlockSize", 12);
        e.magnifierScale = j.value("magnifierScale", 2.0f);
        e.magnifierRadius = j.value("magnifierRadius", 60);
        e.magnifierRadiusY = j.value("magnifierRadiusY", 0);
        e.magnifierCalloutStyle = static_cast<MagnifierCalloutStyle>(std::clamp(
            j.value("magnifierCalloutStyle", static_cast<int>(MagnifierCalloutStyle::DashedDirect)),
            0, static_cast<int>(MagnifierCalloutStyle::COUNT) - 1));

        e.spotlightDimAlpha = j.value("spotlightDimAlpha", 0.55f);
        e.spotlightEllipse = j.value("spotlightEllipse", true);
        e.spotlightShowBorder = j.value("spotlightShowBorder", false);

        e.watermarkText = j.value("watermarkText", std::string{});
        e.watermarkOpacity = j.value("watermarkOpacity", 0.15f);
        e.watermarkAngle = j.value("watermarkAngle", -30.0f);
        e.watermarkSpacing = j.value("watermarkSpacing", 120);

        e.inpaintRadius = j.value("inpaintRadius", 5);
        e.isFreehandMask = j.value("isFreehandMask", false);

        e.replaceOriginalText = j.value("replaceOriginalText", std::string{});
        if (j.contains("replaceSourceRect")) e.replaceSourceRect = deserializeRect(j["replaceSourceRect"]);
        if (j.contains("replaceCharBoxes") && j["replaceCharBoxes"].is_array()) {
            e.replaceCharBoxes.reserve(j["replaceCharBoxes"].size());
            for (const auto& r : j["replaceCharBoxes"]) {
                e.replaceCharBoxes.push_back(deserializeRect(r));
            }
        }
        e.replaceFontClass = j.value("replaceFontClass", 0);
        e.replaceFontWeight = j.value("replaceFontWeight", 400);
        e.replaceOffsetX = j.value("replaceOffsetX", 0.0f);
        e.replaceOffsetY = j.value("replaceOffsetY", 0.0f);
        e.replaceBgMode = j.value("replaceBgMode", 0);
        e.replaceStyleInitialized = j.value("replaceStyleInitialized", false);
        e.replaceReflowRight = j.value("replaceReflowRight", false);
        if (j.contains("replaceRightTailRect")) e.replaceRightTailRect = deserializeRect(j["replaceRightTailRect"]);

        // 剥离临时交互态，确保加载后处于干净待编辑状态
        e.isActive = false;
        e.isEditing = false;
        e.textCaret = 0;
        e.textSelAnchor = 0;
        e.textLastCaretTick = 0;

        out = std::move(e);
        return true;
    } catch (...) {
        return false;
    }
}

void enforceRetentionLimitsLocked(const std::filesystem::path& dir) {
    std::error_code ec;
    if (!std::filesystem::exists(dir, ec)) {
        return;
    }

    struct SidecarPairEntry {
        std::wstring stem;
        std::filesystem::path jsonPath;
        std::filesystem::path pngPath;
        std::filesystem::file_time_type lastWrite{};
        uint64_t totalBytes = 0;
    };

    const std::wstring jsonSuffix(kJsonSuffix);
    const std::wstring pngSuffix(kBasePngSuffix);
    std::unordered_map<std::wstring, SidecarPairEntry> entries;
    std::vector<std::filesystem::path> pngFiles;

    for (const auto& entry : std::filesystem::directory_iterator(dir, ec)) {
        if (ec) break;
        if (!entry.is_regular_file(ec)) continue;
        const std::wstring name = entry.path().filename().wstring();
        if (name.size() > jsonSuffix.size() &&
            name.compare(name.size() - jsonSuffix.size(), jsonSuffix.size(), jsonSuffix) == 0) {
            const std::wstring stem = name.substr(0, name.size() - jsonSuffix.size());
            auto& item = entries[stem];
            item.stem = stem;
            item.jsonPath = entry.path();
            item.pngPath = dir / (stem + pngSuffix);
            item.lastWrite = entry.last_write_time(ec);
            item.totalBytes += entry.file_size(ec);
        } else if (name.size() > pngSuffix.size() &&
                   name.compare(name.size() - pngSuffix.size(), pngSuffix.size(), pngSuffix) == 0) {
            pngFiles.push_back(entry.path());
        }
    }

    // 累加配对 .base.png 体积，并清理孤儿 .base.png
    for (const auto& pngPath : pngFiles) {
        const std::wstring name = pngPath.filename().wstring();
        const std::wstring stem = name.substr(0, name.size() - pngSuffix.size());
        auto it = entries.find(stem);
        if (it != entries.end()) {
            std::error_code szEc;
            it->second.totalBytes += std::filesystem::file_size(pngPath, szEc);
        } else {
            std::error_code rmEc;
            std::filesystem::remove(pngPath, rmEc);
        }
    }

    std::vector<SidecarPairEntry> ordered;
    ordered.reserve(entries.size());
    uint64_t totalBytes = 0;
    for (auto& kv : entries) {
        totalBytes += kv.second.totalBytes;
        ordered.push_back(std::move(kv.second));
    }

    const size_t maxEntries = resolveMaxEntriesLocked();
    const uint64_t maxTotalBytes = resolveMaxTotalBytesLocked();
    if (ordered.size() <= maxEntries && totalBytes <= maxTotalBytes) {
        return;
    }

    // 最旧优先淘汰（按修改时间升序，同时间戳按文件名稳定排序）
    std::sort(ordered.begin(), ordered.end(), [](const SidecarPairEntry& a, const SidecarPairEntry& b) {
        if (a.lastWrite != b.lastWrite) {
            return a.lastWrite < b.lastWrite;
        }
        return a.stem < b.stem;
    });

    size_t remaining = ordered.size();
    for (const auto& item : ordered) {
        if (remaining <= maxEntries && totalBytes <= maxTotalBytes) {
            break;
        }
        std::error_code rmEc;
        std::filesystem::remove(item.jsonPath, rmEc);
        std::filesystem::remove(item.pngPath, rmEc);
        if (totalBytes >= item.totalBytes) {
            totalBytes -= item.totalBytes;
        } else {
            totalBytes = 0;
        }
        --remaining;
    }
}

bool readFileBytes(const std::filesystem::path& path, std::vector<uint8_t>& outBytes) {
    outBytes.clear();
    std::ifstream ifs(path, std::ios::binary | std::ios::ate);
    if (!ifs) return false;
    const std::streamoff sz = ifs.tellg();
    if (sz <= 0 || sz > 256LL * 1024LL * 1024LL) return false;
    outBytes.resize(static_cast<size_t>(sz));
    ifs.seekg(0, std::ios::beg);
    return static_cast<bool>(ifs.read(reinterpret_cast<char*>(outBytes.data()), sz));
}

}  // namespace

std::string MarkupSidecarStore::computeImagePixelHashHex(const cv::Mat& img) {
    cv::Mat bgra;
    if (!normalizeToBgra8(img, bgra)) {
        return {};
    }

    BcryptAlgHandle alg;
    if (!BCRYPT_SUCCESS(BCryptOpenAlgorithmProvider(&alg.handle, BCRYPT_SHA256_ALGORITHM, nullptr, 0)) ||
        !alg.handle) {
        LOG_WARN("MarkupSidecarStore: BCryptOpenAlgorithmProvider(SHA256) failed");
        return {};
    }

    DWORD hashObjSize = 0;
    DWORD cbData = 0;
    if (!BCRYPT_SUCCESS(BCryptGetProperty(
            alg.handle, BCRYPT_OBJECT_LENGTH,
            reinterpret_cast<PUCHAR>(&hashObjSize), sizeof(hashObjSize), &cbData, 0)) ||
        hashObjSize == 0) {
        return {};
    }

    std::vector<uint8_t> hashObj(hashObjSize);
    BcryptHashHandle hash;
    if (!BCRYPT_SUCCESS(BCryptCreateHash(
            alg.handle, &hash.handle, hashObj.data(), hashObjSize, nullptr, 0, 0)) ||
        !hash.handle) {
        return {};
    }

    auto feed = [&](const void* ptr, size_t len) -> bool {
        if (len == 0) return true;
        return BCRYPT_SUCCESS(BCryptHashData(
            hash.handle,
            const_cast<PUCHAR>(static_cast<const uint8_t*>(ptr)),
            static_cast<ULONG>(len),
            0));
    };

    const uint32_t w = static_cast<uint32_t>(bgra.cols);
    const uint32_t h = static_cast<uint32_t>(bgra.rows);
    const uint8_t dimHeader[8] = {
        static_cast<uint8_t>(w & 0xFFu),
        static_cast<uint8_t>((w >> 8) & 0xFFu),
        static_cast<uint8_t>((w >> 16) & 0xFFu),
        static_cast<uint8_t>((w >> 24) & 0xFFu),
        static_cast<uint8_t>(h & 0xFFu),
        static_cast<uint8_t>((h >> 8) & 0xFFu),
        static_cast<uint8_t>((h >> 16) & 0xFFu),
        static_cast<uint8_t>((h >> 24) & 0xFFu),
    };

    if (!feed(kPixelHashMagic, sizeof(kPixelHashMagic)) || !feed(dimHeader, sizeof(dimHeader))) {
        return {};
    }

    const size_t rowBytes = static_cast<size_t>(w) * 4u;
    for (int y = 0; y < bgra.rows; ++y) {
        if (!feed(bgra.ptr<uint8_t>(y), rowBytes)) {
            return {};
        }
    }

    std::array<uint8_t, 32> digest{};
    if (!BCRYPT_SUCCESS(BCryptFinishHash(hash.handle, digest.data(), static_cast<ULONG>(digest.size()), 0))) {
        return {};
    }
    return bytesToLowerHex(digest.data(), digest.size());
}

bool MarkupSidecarStore::loadImageFileAsMat(const std::filesystem::path& imagePath, cv::Mat& outImage) {
    outImage.release();
    if (imagePath.empty()) return false;
    std::vector<uint8_t> raw;
    if (!readFileBytes(imagePath, raw) || raw.empty()) {
        return false;
    }
    try {
        cv::Mat decoded = cv::imdecode(raw, cv::IMREAD_UNCHANGED);
        if (decoded.empty() || decoded.cols <= 0 || decoded.rows <= 0) {
            return false;
        }
        outImage = std::move(decoded);
        return true;
    } catch (const std::exception& ex) {
        LOG_WARN("MarkupSidecarStore: failed to decode image file: {}", ex.what());
        return false;
    }
}

bool MarkupSidecarStore::isEnabled() {
    return tools3000::core::ConfigManager::instance().get<bool>("/capture/keepEditableLayers", true);
}

std::string MarkupSidecarStore::normalizeReannotateClipboardPolicy(std::string_view raw) {
    size_t start = 0;
    while (start < raw.size() && std::isspace(static_cast<unsigned char>(raw[start]))) ++start;
    size_t end = raw.size();
    while (end > start && std::isspace(static_cast<unsigned char>(raw[end - 1]))) --end;
    std::string lower(raw.substr(start, end - start));
    std::transform(lower.begin(), lower.end(), lower.begin(), [](unsigned char c) {
        return static_cast<char>(std::tolower(c));
    });
    if (lower == kReannotatePolicyReplaceBase) {
        return kReannotatePolicyReplaceBase;
    }
    return kReannotatePolicyAppend;
}

std::string MarkupSidecarStore::configuredReannotateClipboardPolicy() {
    return normalizeReannotateClipboardPolicy(
        tools3000::core::ConfigManager::instance().get<std::string>(
            "/capture/reannotateClipboardPolicy", "append"));
}

bool MarkupSidecarStore::isReplaceBaseClipboardPolicy() {
    return configuredReannotateClipboardPolicy() == kReannotatePolicyReplaceBase;
}

nlohmann::json MarkupSidecarStore::serializeElementsToJson(const std::vector<MarkupElement>& elements,
                                                           int baseWidth,
                                                           int baseHeight,
                                                           const std::string& baseHash) {
    nlohmann::json arr = nlohmann::json::array();
    for (const auto& elem : elements) {
        arr.push_back(serializeElement(elem));
    }
    const auto nowMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::system_clock::now().time_since_epoch()).count();
    nlohmann::json doc{
        {"version", kSidecarSchemaVersion},
        {"baseWidth", baseWidth},
        {"baseHeight", baseHeight},
        {"updatedAtMs", nowMs},
        {"elements", std::move(arr)}
    };
    if (isValidSha256Hex(baseHash)) {
        doc["baseHash"] = baseHash;
    }
    return doc;
}

bool MarkupSidecarStore::deserializeElementsFromJson(const nlohmann::json& j,
                                                     std::vector<MarkupElement>& outElements,
                                                     int* outBaseWidth,
                                                     int* outBaseHeight) {
    outElements.clear();
    if (!j.is_object()) return false;
    const int ver = j.value("version", 0);
    if (ver != kSidecarSchemaVersion) {
        return false;
    }
    if (!j.contains("elements") || !j["elements"].is_array()) {
        return false;
    }
    const int bw = j.value("baseWidth", 0);
    const int bh = j.value("baseHeight", 0);
    if (outBaseWidth) *outBaseWidth = bw;
    if (outBaseHeight) *outBaseHeight = bh;

    std::vector<MarkupElement> parsed;
    parsed.reserve(j["elements"].size());
    for (const auto& item : j["elements"]) {
        MarkupElement elem{};
        if (!deserializeElement(item, elem)) {
            return false;
        }
        parsed.push_back(std::move(elem));
    }
    outElements = std::move(parsed);
    return true;
}

std::filesystem::path MarkupSidecarStore::getStorageDirectory() {
    std::lock_guard<std::mutex> lock(g_sidecarMutex);
    return resolveStorageDirectoryLocked();
}

void MarkupSidecarStore::setStorageDirectoryForTesting(const std::filesystem::path& dir) {
    std::lock_guard<std::mutex> lock(g_sidecarMutex);
    g_testStorageDirOverride = dir;
}

void MarkupSidecarStore::setRetentionLimitsForTesting(size_t maxEntries, uint64_t maxTotalBytes) {
    std::lock_guard<std::mutex> lock(g_sidecarMutex);
    g_testMaxEntriesOverride = maxEntries;
    g_testMaxBytesOverride = maxTotalBytes;
}

void MarkupSidecarStore::resetTestingOverrides() {
    std::lock_guard<std::mutex> lock(g_sidecarMutex);
    g_testStorageDirOverride.clear();
    g_testMaxEntriesOverride = 0;
    g_testMaxBytesOverride = 0;
}

bool MarkupSidecarStore::hasSidecarForMat(const cv::Mat& renderedImage) {
    const std::string hashHex = computeImagePixelHashHex(renderedImage);
    if (!isValidSha256Hex(hashHex)) return false;

    std::lock_guard<std::mutex> lock(g_sidecarMutex);
    const auto dir = resolveStorageDirectoryLocked();
    const std::wstring wHash(hashHex.begin(), hashHex.end());
    const auto jsonPath = dir / (wHash + kJsonSuffix);
    const auto pngPath = dir / (wHash + kBasePngSuffix);
    std::error_code ec;
    return std::filesystem::is_regular_file(jsonPath, ec) &&
           std::filesystem::is_regular_file(pngPath, ec);
}

bool MarkupSidecarStore::hasSidecarForImageFile(const std::filesystem::path& pngPath) {
    cv::Mat decoded;
    if (!loadImageFileAsMat(pngPath, decoded)) {
        return false;
    }
    return hasSidecarForMat(decoded);
}

bool MarkupSidecarStore::saveSidecar(const cv::Mat& renderedImage,
                                     const cv::Mat& cleanBaseImage,
                                     const std::vector<MarkupElement>& elements,
                                     std::string* outRenderedHash,
                                     std::string* outBaseHash) {
    if (outRenderedHash) outRenderedHash->clear();
    if (outBaseHash) outBaseHash->clear();
    if (!isEnabled()) {
        return false;
    }
    if (renderedImage.empty() || cleanBaseImage.empty() || elements.empty()) {
        return false;
    }

    const std::string hashHex = computeImagePixelHashHex(renderedImage);
    if (!isValidSha256Hex(hashHex)) {
        return false;
    }
    const std::string baseHashHex = computeImagePixelHashHex(cleanBaseImage);

    std::vector<uint8_t> pngBytes;
    try {
        const std::vector<int> params = {cv::IMWRITE_PNG_COMPRESSION, 1};
        if (!cv::imencode(".png", cleanBaseImage, pngBytes, params) || pngBytes.empty()) {
            LOG_WARN("MarkupSidecarStore: failed to encode clean base PNG for sidecar {}", hashHex.substr(0, 12));
            return false;
        }
    } catch (const std::exception& ex) {
        LOG_WARN("MarkupSidecarStore: exception while encoding base PNG: {}", ex.what());
        return false;
    }

    const nlohmann::json doc =
        serializeElementsToJson(elements, cleanBaseImage.cols, cleanBaseImage.rows, baseHashHex);
    const std::string jsonStr = doc.dump(-1, ' ', false, nlohmann::json::error_handler_t::replace);
    if (jsonStr.empty()) {
        return false;
    }

    std::lock_guard<std::mutex> lock(g_sidecarMutex);
    const auto dir = resolveStorageDirectoryLocked();
    std::error_code ec;
    std::filesystem::create_directories(dir, ec);
    if (ec) {
        LOG_WARN("MarkupSidecarStore: failed to create sidecar storage directory");
        return false;
    }

    const std::wstring wHash(hashHex.begin(), hashHex.end());
    const auto basePngPath = dir / (wHash + kBasePngSuffix);
    const auto jsonPath = dir / (wHash + kJsonSuffix);

    // 先原子写入干净底图，再原子写入矢量元数据，确保只要 .t3kmark.json 存在其 .base.png 必已完整落盘
    if (!tools3000::common::atomicWriteBinaryFileWithFlush(
            basePngPath.wstring(), pngBytes.data(), pngBytes.size(), /*flushToDisk=*/false)) {
        LOG_WARN("MarkupSidecarStore: failed to write base PNG for sidecar {}", hashHex.substr(0, 12));
        return false;
    }
    if (!tools3000::common::atomicWriteBinaryFileWithFlush(
            jsonPath.wstring(), std::string_view(jsonStr), /*flushToDisk=*/false)) {
        std::error_code rmEc;
        std::filesystem::remove(basePngPath, rmEc);
        LOG_WARN("MarkupSidecarStore: failed to write metadata JSON for sidecar {}", hashHex.substr(0, 12));
        return false;
    }

    enforceRetentionLimitsLocked(dir);
    if (outRenderedHash) *outRenderedHash = hashHex;
    if (outBaseHash) *outBaseHash = baseHashHex;
    LOG_DEBUG("MarkupSidecarStore: saved sidecar hash={} baseHash={} elements={} base={}x{}",
              hashHex.substr(0, 12),
              baseHashHex.size() >= 12 ? baseHashHex.substr(0, 12) : baseHashHex,
              elements.size(), cleanBaseImage.cols, cleanBaseImage.rows);
    return true;
}

SidecarStorageStats MarkupSidecarStore::getStorageStats() {
    SidecarStorageStats stats{};
    std::lock_guard<std::mutex> lock(g_sidecarMutex);
    const auto dir = resolveStorageDirectoryLocked();
    std::error_code ec;
    if (!std::filesystem::exists(dir, ec) || !std::filesystem::is_directory(dir, ec)) {
        return stats;
    }

    const std::wstring_view jsonSuffix(kJsonSuffix);
    const std::wstring_view pngSuffix(kBasePngSuffix);
    for (const auto& entry : std::filesystem::directory_iterator(dir, ec)) {
        if (ec) break;
        if (!entry.is_regular_file(ec)) continue;
        const std::wstring name = entry.path().filename().wstring();
        const bool isJson = endsWithWide(name, jsonSuffix);
        const bool isPng = !isJson && endsWithWide(name, pngSuffix);
        if (!isJson && !isPng) continue;

        std::error_code szEc;
        const uint64_t fsz = entry.file_size(szEc);
        if (!szEc) {
            stats.totalBytes += fsz;
        }
        if (isJson) {
            ++stats.entryCount;
        }
    }
    return stats;
}

SidecarStorageStats MarkupSidecarStore::clearAllSidecars() {
    SidecarStorageStats cleared{};
    std::lock_guard<std::mutex> lock(g_sidecarMutex);
    const auto dir = resolveStorageDirectoryLocked();
    std::error_code ec;
    if (!std::filesystem::exists(dir, ec) || !std::filesystem::is_directory(dir, ec)) {
        return cleared;
    }

    const std::wstring_view jsonSuffix(kJsonSuffix);
    const std::wstring_view pngSuffix(kBasePngSuffix);
    std::vector<std::filesystem::path> toRemove;
    for (const auto& entry : std::filesystem::directory_iterator(dir, ec)) {
        if (ec) break;
        if (!entry.is_regular_file(ec)) continue;
        const std::wstring name = entry.path().filename().wstring();
        const bool isJson = endsWithWide(name, jsonSuffix);
        const bool isPng = !isJson && endsWithWide(name, pngSuffix);
        if (!isJson && !isPng) continue;

        std::error_code szEc;
        const uint64_t fsz = entry.file_size(szEc);
        if (!szEc) {
            cleared.totalBytes += fsz;
        }
        if (isJson) {
            ++cleared.entryCount;
        }
        toRemove.push_back(entry.path());
    }

    for (const auto& p : toRemove) {
        std::error_code rmEc;
        std::filesystem::remove(p, rmEc);
    }
    LOG_INFO("MarkupSidecarStore: cleared all sidecars (entries={}, bytes={})",
             cleared.entryCount, cleared.totalBytes);
    return cleared;
}

bool MarkupSidecarStore::deleteSidecarByHashHex(const std::string& renderedHashHex) {
    if (!isValidSha256Hex(renderedHashHex)) {
        return false;
    }
    std::lock_guard<std::mutex> lock(g_sidecarMutex);
    const auto dir = resolveStorageDirectoryLocked();
    const std::wstring wHash(renderedHashHex.begin(), renderedHashHex.end());
    const auto jsonPath = dir / (wHash + kJsonSuffix);
    const auto pngPath = dir / (wHash + kBasePngSuffix);

    std::error_code ec1;
    std::error_code ec2;
    const bool removedJson = std::filesystem::remove(jsonPath, ec1);
    const bool removedPng = std::filesystem::remove(pngPath, ec2);
    if (removedJson || removedPng) {
        LOG_DEBUG("MarkupSidecarStore: deleted sidecar hash={}", renderedHashHex.substr(0, 12));
        return true;
    }
    return false;
}

bool MarkupSidecarStore::deleteSidecarForMat(const cv::Mat& renderedImage) {
    if (renderedImage.empty()) return false;
    const std::string hashHex = computeImagePixelHashHex(renderedImage);
    return deleteSidecarByHashHex(hashHex);
}

bool MarkupSidecarStore::deleteSidecarForImageFile(const std::filesystem::path& imagePath) {
    if (imagePath.empty()) return false;
    cv::Mat decoded;
    if (!loadImageFileAsMat(imagePath, decoded) || decoded.empty()) {
        return false;
    }
    return deleteSidecarForMat(decoded);
}

bool MarkupSidecarStore::deleteSidecarForPngBytes(const std::vector<uint8_t>& pngBytes) {
    if (pngBytes.empty()) return false;
    try {
        cv::Mat decoded = cv::imdecode(pngBytes, cv::IMREAD_UNCHANGED);
        if (decoded.empty() || decoded.cols <= 0 || decoded.rows <= 0) {
            return false;
        }
        return deleteSidecarForMat(decoded);
    } catch (const std::exception& ex) {
        LOG_WARN("MarkupSidecarStore: failed to decode PNG bytes for deletion: {}", ex.what());
        return false;
    }
}

size_t MarkupSidecarStore::pruneOtherSidecarsForBaseHash(const std::string& baseHash,
                                                         const std::string& keepRenderedHash) {
    if (!isValidSha256Hex(baseHash)) {
        return 0;
    }

    std::lock_guard<std::mutex> lock(g_sidecarMutex);
    const auto dir = resolveStorageDirectoryLocked();
    std::error_code ec;
    if (!std::filesystem::exists(dir, ec) || !std::filesystem::is_directory(dir, ec)) {
        return 0;
    }

    const std::wstring_view jsonSuffix(kJsonSuffix);
    const std::wstring pngSuffix(kBasePngSuffix);
    const std::wstring keepW(keepRenderedHash.begin(), keepRenderedHash.end());
    std::vector<std::wstring> stemsToDelete;

    for (const auto& entry : std::filesystem::directory_iterator(dir, ec)) {
        if (ec) break;
        if (!entry.is_regular_file(ec)) continue;
        const std::wstring name = entry.path().filename().wstring();
        if (!endsWithWide(name, jsonSuffix)) continue;
        const std::wstring stem = name.substr(0, name.size() - jsonSuffix.size());
        if (!keepW.empty() && stem == keepW) continue;

        std::vector<uint8_t> raw;
        if (!readFileBytes(entry.path(), raw) || raw.empty()) continue;
        nlohmann::json doc = nlohmann::json::parse(raw.begin(), raw.end(), nullptr, false);
        if (doc.is_discarded() || !doc.is_object()) continue;
        if (doc.value("baseHash", std::string{}) == baseHash) {
            stemsToDelete.push_back(stem);
        }
    }

    size_t pruned = 0;
    for (const auto& stem : stemsToDelete) {
        std::error_code rmEc1;
        std::error_code rmEc2;
        const bool rmJson = std::filesystem::remove(dir / (stem + std::wstring(kJsonSuffix)), rmEc1);
        const bool rmPng = std::filesystem::remove(dir / (stem + pngSuffix), rmEc2);
        if (rmJson || rmPng) {
            ++pruned;
        }
    }
    if (pruned > 0) {
        LOG_DEBUG("MarkupSidecarStore: pruned {} older sidecar(s) for baseHash={}",
                  pruned, baseHash.substr(0, 12));
    }
    return pruned;
}

bool MarkupSidecarStore::restoreCleanPinFromSidecar(const cv::Mat& renderedImage,
                                                    cv::Mat& outCleanRendered,
                                                    cv::Mat& outCleanBase,
                                                    std::vector<MarkupElement>& outElements) {
    outCleanRendered.release();
    outCleanBase.release();
    outElements.clear();
    if (renderedImage.empty()) {
        return false;
    }
    if (!loadSidecarForMat(renderedImage, outCleanBase, outElements) ||
        outCleanBase.empty() || outElements.empty()) {
        outCleanBase.release();
        outElements.clear();
        return false;
    }

    MarkupEngine engine;
    engine.setBaseImage(outCleanBase);
    engine.importElements(outElements);
    outCleanRendered = engine.getCompositeImage(false, false);
    if (outCleanRendered.empty()) {
        outCleanBase.release();
        outElements.clear();
        return false;
    }
    return true;
}

std::string MarkupSidecarStore::resolveBaseGroupKey(const cv::Mat& cleanBaseImage,
                                                    const std::vector<MarkupElement>& /*elements*/,
                                                    bool& outReplaceSameGroup) {
    outReplaceSameGroup = false;
    if (cleanBaseImage.empty()) {
        return {};
    }
    const std::string baseHash = computeImagePixelHashHex(cleanBaseImage);
    if (!isValidSha256Hex(baseHash)) {
        return {};
    }
    outReplaceSameGroup = isReplaceBaseClipboardPolicy();
    return baseHash;
}

bool MarkupSidecarStore::saveSidecarAndPruneIfReplaceBase(const cv::Mat& exportedImage,
                                                          const cv::Mat& cleanBaseImage,
                                                          const std::vector<MarkupElement>& elements,
                                                          bool replaceSameBase) {
    if (exportedImage.empty() || cleanBaseImage.empty()) {
        return false;
    }
    if (elements.empty()) {
        if (replaceSameBase) {
            const std::string baseHash = computeImagePixelHashHex(cleanBaseImage);
            if (isValidSha256Hex(baseHash)) {
                (void)pruneOtherSidecarsForBaseHash(baseHash, {});
            }
        }
        return false;
    }
    std::string renderedHash;
    std::string baseHash;
    if (!saveSidecar(exportedImage, cleanBaseImage, elements, &renderedHash, &baseHash)) {
        return false;
    }
    if (replaceSameBase && !baseHash.empty() && !renderedHash.empty()) {
        (void)pruneOtherSidecarsForBaseHash(baseHash, renderedHash);
    }
    return true;
}

void MarkupSidecarStore::registerEditableLayersRpcHandlers() {
    auto& mb = tools3000::core::MessageBridge::instance();
    mb.registerHandler("capture.getEditableLayersStats", [](const nlohmann::json&) -> nlohmann::json {
        const auto st = MarkupSidecarStore::getStorageStats();
        return {
            {"success", true},
            {"entryCount", st.entryCount},
            {"totalBytes", st.totalBytes}
        };
    });
    mb.registerHandler("capture.clearEditableLayers", [](const nlohmann::json&) -> nlohmann::json {
        const auto cleared = MarkupSidecarStore::clearAllSidecars();
        return {
            {"success", true},
            {"clearedCount", cleared.entryCount},
            {"clearedBytes", cleared.totalBytes}
        };
    });
    mb.markMethodAsync("capture.getEditableLayersStats");
    mb.markMethodAsync("capture.clearEditableLayers");
}

void MarkupSidecarStore::enqueueAsyncDeleteForImages(std::vector<std::filesystem::path> imagePaths,
                                                     std::vector<std::vector<uint8_t>> preloadedPngBytes) {
    if (imagePaths.empty() && preloadedPngBytes.empty()) {
        return;
    }
    std::lock_guard<std::mutex> lock(g_deleteWorkerMutex);
    if (g_deleteWorkerShuttingDown) {
        return;
    }
    if (!g_deleteWorker.joinable()) {
        g_deleteWorker = std::jthread([](std::stop_token st) { runSidecarDeleteWorkerLoop(st); });
    }
    SidecarDeleteJob job{};
    job.imagePaths = std::move(imagePaths);
    job.preloadedPngBytes = std::move(preloadedPngBytes);
    g_deleteQueue.push_back(std::move(job));
    g_deleteWorkerCv.notify_one();
}

void MarkupSidecarStore::shutdownAsyncDeleteWorker() {
    std::jthread workerToJoin;
    {
        std::lock_guard<std::mutex> lock(g_deleteWorkerMutex);
        g_deleteWorkerShuttingDown = true;
        g_deleteQueue.clear();
        if (g_deleteWorker.joinable()) {
            g_deleteWorker.request_stop();
            workerToJoin = std::move(g_deleteWorker);
        }
        g_deleteWorkerCv.notify_all();
    }
    if (workerToJoin.joinable()) {
        workerToJoin.join();
    }
    {
        std::lock_guard<std::mutex> lock(g_deleteWorkerMutex);
        g_deleteWorkerShuttingDown = false;
    }
}

bool MarkupSidecarStore::loadSidecarForMat(const cv::Mat& renderedImage,
                                           cv::Mat& outCleanBase,
                                           std::vector<MarkupElement>& outElements) {
    outCleanBase.release();
    outElements.clear();

    const std::string hashHex = computeImagePixelHashHex(renderedImage);
    if (!isValidSha256Hex(hashHex)) {
        return false;
    }

    std::filesystem::path jsonPath;
    std::filesystem::path pngPath;
    {
        std::lock_guard<std::mutex> lock(g_sidecarMutex);
        const auto dir = resolveStorageDirectoryLocked();
        const std::wstring wHash(hashHex.begin(), hashHex.end());
        jsonPath = dir / (wHash + kJsonSuffix);
        pngPath = dir / (wHash + kBasePngSuffix);
        std::error_code ec;
        if (!std::filesystem::is_regular_file(jsonPath, ec) ||
            !std::filesystem::is_regular_file(pngPath, ec)) {
            return false;
        }
    }

    std::vector<uint8_t> jsonBytes;
    if (!readFileBytes(jsonPath, jsonBytes) || jsonBytes.empty()) {
        return false;
    }

    nlohmann::json doc = nlohmann::json::parse(jsonBytes.begin(), jsonBytes.end(), nullptr, false);
    if (doc.is_discarded()) {
        LOG_WARN("MarkupSidecarStore: corrupted sidecar JSON for hash {}", hashHex.substr(0, 12));
        return false;
    }

    std::vector<MarkupElement> parsedElements;
    int expectedW = 0;
    int expectedH = 0;
    if (!deserializeElementsFromJson(doc, parsedElements, &expectedW, &expectedH)) {
        return false;
    }

    cv::Mat baseImg;
    if (!loadImageFileAsMat(pngPath, baseImg) || baseImg.empty()) {
        return false;
    }
    if ((expectedW > 0 && baseImg.cols != expectedW) ||
        (expectedH > 0 && baseImg.rows != expectedH)) {
        LOG_WARN("MarkupSidecarStore: sidecar base dimensions mismatch ({}x{} vs {}x{})",
                 baseImg.cols, baseImg.rows, expectedW, expectedH);
        return false;
    }

    // 刷新 LRU 时间戳（最佳努力，不影响加载成功）
    {
        std::lock_guard<std::mutex> lock(g_sidecarMutex);
        std::error_code touchEc;
        std::filesystem::last_write_time(jsonPath, std::filesystem::file_time_type::clock::now(), touchEc);
    }

    outCleanBase = std::move(baseImg);
    outElements = std::move(parsedElements);
    return true;
}

bool MarkupSidecarStore::loadSidecarForImageFile(const std::filesystem::path& pngPath,
                                                 cv::Mat& outCleanBase,
                                                 std::vector<MarkupElement>& outElements,
                                                 cv::Mat* outLoadedImage) {
    cv::Mat loaded;
    if (!loadImageFileAsMat(pngPath, loaded) || loaded.empty()) {
        return false;
    }
    if (outLoadedImage) {
        *outLoadedImage = loaded;
    }
    return loadSidecarForMat(loaded, outCleanBase, outElements);
}

}  // namespace tools3000::capture
