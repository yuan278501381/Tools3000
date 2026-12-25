// ─────────────────────────────────────────────────────────────────────────────
// GestureEngine.cpp — 手势引擎实现
// ─────────────────────────────────────────────────────────────────────────────

#include "gesture/GestureEngine.h"
#include "gesture/BuiltinCommands.h"
#include "gesture/GestureDispatchWorker.h"
#include "gesture/GestureTrailOverlay.h"
#include "core/stats/StatsManager.h"
#include "gesture/GestureInputPolicy.h"
#include "gesture/MonitorBrightnessController.h"
#include "core/logger/Logger.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/TraceId.h"
#include "core/utils/UiThreadJoin.h"
#include "core/utils/VirtualDesktopController.h"
#include "core/utils/WinUtils.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/MouseHook.h"

#include <algorithm>
#include <cctype>
#include <cmath>
#include <cstdint>
#include <ctime>
#include <iomanip>
#include <sstream>
#include <string>
#include <string_view>
#include <thread>
#include <unordered_set>
#include <vector>
#include <timeapi.h>

#pragma comment(lib, "winmm.lib")

namespace tools3000::gesture {

namespace {

// 统一 Profile 查表单一事实源（Aitiy 分层覆盖模型）：
//   1. 应用 Profile 显式定义且 enabled == true  -> 执行本应用覆写动作（含 ActionType::None）；
//   2. 应用 Profile 显式定义且 enabled == false -> 阻断执行且绝不回退到全局 Profile；
//   3. 应用 Profile 未定义该手势 -> 自动无缝继承执行全局 Profile ("default") 中启用的同名手势。
std::optional<GestureMapping> lookupProfileMapping(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& fallback,
    const std::string& code) {
    const auto resolved = resolveEffectiveMapping(profile, fallback, code);
    return resolved.isActive() ? resolved.mapping : std::nullopt;
}

std::optional<GestureMapping> lookupGestureMapping(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& fallback,
    const std::string& fullCode,
    const std::string& bareCode,
    bool allowBareFallback = false,
    bool* outBlockedByApp = nullptr) {
    if (outBlockedByApp) *outBlockedByApp = false;
    auto probe = [&](const std::string& code) -> std::optional<GestureMapping> {
        const auto res = resolveEffectiveMapping(profile, fallback, code);
        if (res.isActive()) return res.mapping;
        if (res.isExplicitlyBlockedByApp() && outBlockedByApp) *outBlockedByApp = true;
        return std::nullopt;
    };
    if (fullCode == bareCode) return probe(bareCode);
    if (auto mapping = probe(fullCode)) return mapping;
    if ((outBlockedByApp && *outBlockedByApp) || !allowBareFallback) return std::nullopt;
    return probe(bareCode);
}

std::string toUpperAscii(std::string_view text) {
    std::string out;
    out.reserve(text.size());
    for (unsigned char ch : text) {
        out.push_back(static_cast<char>(std::toupper(ch)));
    }
    return out;
}

constexpr double kLeadingInertiaMaxPx = 38.0;
constexpr double kLeadingInertiaLargeStrokeRatio = 0.12;
constexpr double kLeadingInertiaMaxRatio = 0.28;
constexpr double kLeadingInertiaMinSecondSegPx = 60.0;

struct ResolvedGestureMatch {
    std::optional<GestureMapping> mapping;
    std::string matchedCode;
    bool isLeadingInertiaTrim = false;
    std::string trimmedCode;
    double trimmedLeadingLen = 0.0;
    bool isShapeFallback = false;
    int shapeSimilarity = 0;
    ShapeMatchDiagnostics shapeDiag;
};

std::vector<ShapeMatchCandidate> collectShapeMatchCandidates(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& fallback,
    const std::string& requiredPrefix) {
    return collectDirectionShapeMatchCandidates(profile, fallback, requiredPrefix);
}

ProfileRecognitionHints computeProfileRecognitionHints(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& fallback,
    const std::string& requiredPrefix,
    bool allowBareFallback = false) {
    return computeEffectiveProfileRecognitionHints(profile, fallback, requiredPrefix, allowBareFallback);
}

ResolvedGestureMatch resolveGestureMappingWithShapeFallback(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& fallback,
    const std::string& fullCode,
    const std::string& bareCode,
    const std::string& requiredPrefix,
    const std::vector<TrackPoint>& rawPoints,
    int shapeThresholdPercent,
    int minSegDist,
    const std::vector<RecognizedSegmentInfo>* simplifiedSegments = nullptr,
    double dpiScale = 1.0,
    const std::vector<CompiledShapeTemplate>* compiledPrimaryTemplates = nullptr,
    const std::vector<CompiledShapeTemplate>* compiledBareTemplates = nullptr,
    bool allowBareFallback = false,
    const std::vector<CompiledNamedShapeTemplate>* compiledPrimaryNamed = nullptr,
    const std::vector<CompiledNamedShapeTemplate>* compiledBareNamed = nullptr,
    const std::vector<CustomGestureShape>* customShapes = nullptr) {
    ResolvedGestureMatch resolved;
    bool blockedByApp = false;
    if (!bareCode.empty()) {
        resolved.mapping = lookupGestureMapping(
            profile, fallback, fullCode, bareCode, allowBareFallback, &blockedByApp);
        if (resolved.mapping) {
            resolved.matchedCode = resolved.mapping->gestureCode;
            return resolved;
        }
        // 应用显式禁用了该精确手势时立即阻断，既不回退全局，也不允许被形状兜底误触发其他规则
        if (blockedByApp) {
            return resolved;
        }
    }

    const double s = std::clamp(std::isfinite(dpiScale) ? dpiScale : 1.0, 1.0, 4.0);

    // 第 1.5 级：32 点 $1 自由形状轨迹库 (SHAPE:*) 优先匹配（精确方向未绑定时立即命中，支持实时 HUD 同源）
    if (rawPoints.size() >= 4) {
        const int namedThreshold = (shapeThresholdPercent >= 100)
            ? kDefaultNamedShapeMatchThreshold
            : std::clamp(shapeThresholdPercent - 3, 68, 85);
        auto tryNamedTemplates = [&](const std::vector<CompiledNamedShapeTemplate>& templates) -> bool {
            if (templates.empty()) return false;
            ShapeMatchDiagnostics diag{};
            const auto best = matchBestNamedShapeTemplate(
                rawPoints, templates, namedThreshold, minSegDist, &diag, s);
            if (diag.top1Percent > resolved.shapeDiag.top1Percent) resolved.shapeDiag = diag;
            if (!best) return false;
            if (auto mapping = lookupProfileMapping(profile, fallback, best->code)) {
                resolved.mapping = std::move(mapping);
                resolved.matchedCode = best->code;
                resolved.isShapeFallback = true;
                resolved.shapeSimilarity = best->similarityPercent;
                resolved.shapeDiag = diag;
                return true;
            }
            return false;
        };
        static const std::vector<CustomGestureShape> kEmptyCustomShapes;
        const auto& customRef = customShapes ? *customShapes : kEmptyCustomShapes;
        if (compiledPrimaryNamed) {
            if (tryNamedTemplates(*compiledPrimaryNamed)) return resolved;
        } else {
            const auto dynNamed = collectAndCompileNamedShapeTemplates(profile, fallback, requiredPrefix, customRef);
            if (tryNamedTemplates(dynNamed)) return resolved;
        }
        if (allowBareFallback) {
            if (compiledBareNamed) {
                if (tryNamedTemplates(*compiledBareNamed)) return resolved;
            } else {
                const auto dynBare = collectAndCompileNamedShapeTemplates(profile, fallback, "", customRef);
                if (tryNamedTemplates(dynBare)) return resolved;
            }
        }
    }

    // 第 2 级：高速连划起笔微惯性回拉裁噪（大尺寸轨迹按次段长度 12% 比例放宽上限，严禁固定 38px 阻断大框起笔抖动裁噪）
    if (simplifiedSegments && simplifiedSegments->size() >= 3) {
        const auto& seg0 = (*simplifiedSegments)[0];
        const auto& seg1 = (*simplifiedSegments)[1];
        const double maxLeadingPx = (std::max)(kLeadingInertiaMaxPx * s, seg1.length * kLeadingInertiaLargeStrokeRatio);
        if (seg0.length > 0.0 &&
            seg0.length <= maxLeadingPx &&
            seg1.length >= kLeadingInertiaMinSecondSegPx * s &&
            seg0.length <= seg1.length * kLeadingInertiaMaxRatio) {
            std::vector<Direction> trimmedDirs;
            trimmedDirs.reserve(simplifiedSegments->size() - 1);
            for (size_t i = 1; i < simplifiedSegments->size(); ++i) {
                trimmedDirs.push_back((*simplifiedSegments)[i].dir);
            }
            const std::string trimmedBare = directionsToCode(trimmedDirs);
            if (!trimmedBare.empty()) {
                if (auto mapping = lookupGestureMapping(
                        profile, fallback, requiredPrefix + trimmedBare, trimmedBare, allowBareFallback)) {
                    resolved.mapping = std::move(mapping);
                    resolved.matchedCode = resolved.mapping->gestureCode;
                    resolved.isLeadingInertiaTrim = true;
                    resolved.trimmedCode = trimmedBare;
                    resolved.trimmedLeadingLen = seg0.length;
                    return resolved;
                }
            }
        }
    }

    if (shapeThresholdPercent >= 100 || rawPoints.size() < 2) return resolved;

    auto tryCompiled = [&](const std::vector<CompiledShapeTemplate>& templates) -> bool {
        if (templates.empty()) return false;
        ShapeMatchDiagnostics diag{};
        const auto best = matchBestCompiledGestureShape(
            rawPoints, templates, shapeThresholdPercent, minSegDist, &diag, s);
        if (diag.top1Percent > resolved.shapeDiag.top1Percent) resolved.shapeDiag = diag;
        if (!best) return false;
        if (auto mapping = lookupProfileMapping(profile, fallback, best->code)) {
            resolved.mapping = std::move(mapping);
            resolved.matchedCode = best->code;
            resolved.isShapeFallback = true;
            resolved.shapeSimilarity = best->similarityPercent;
            resolved.shapeDiag = diag;
            return true;
        }
        return false;
    };

    auto tryPrefix = [&](const std::string& prefix) -> bool {
        const auto candidates = collectShapeMatchCandidates(profile, fallback, prefix);
        if (candidates.empty()) return false;
        ShapeMatchDiagnostics diag{};
        const auto best = matchBestGestureShape(rawPoints, candidates, shapeThresholdPercent, minSegDist, &diag, s);
        if (diag.top1Percent > resolved.shapeDiag.top1Percent) resolved.shapeDiag = diag;
        if (!best) return false;
        if (auto mapping = lookupProfileMapping(profile, fallback, best->code)) {
            resolved.mapping = std::move(mapping);
            resolved.matchedCode = best->code;
            resolved.isShapeFallback = true;
            resolved.shapeSimilarity = best->similarityPercent;
            resolved.shapeDiag = diag;
            return true;
        }
        return false;
    };

    if (compiledPrimaryTemplates) {
        if (tryCompiled(*compiledPrimaryTemplates)) return resolved;
    } else if (tryPrefix(requiredPrefix)) {
        return resolved;
    }

    if (allowBareFallback) {
        if (compiledBareTemplates) tryCompiled(*compiledBareTemplates);
        else tryPrefix("");
    }
    return resolved;
}

RecognizerConfig sanitizeRecognizerConfig(RecognizerConfig cfg) noexcept {
    cfg.minSegmentDistance = std::clamp(cfg.minSegmentDistance, 5, 200);
    cfg.samplingInterval = std::clamp(cfg.samplingInterval, 1, 32);
    if (!std::isfinite(cfg.angleToleranceDeg)) {
        cfg.angleToleranceDeg = 22.5;
    } else {
        cfg.angleToleranceDeg = std::clamp(cfg.angleToleranceDeg, 5.0, 45.0);
    }
    cfg.maxDirections = std::clamp(cfg.maxDirections, 1, 15);
    return cfg;
}

bool isRemoteOrVmClientWindow(HWND rootHwnd) {
    if (!rootHwnd || !IsWindow(rootHwnd)) {
        return false;
    }
    const std::string exeLower = tools3000::core::WinUtils::toLower(
        tools3000::core::WinUtils::getProcessNameFromWindow(rootHwnd));
    if (exeLower.empty()) {
        return false;
    }

    // 专用远程桌面与虚拟机客户机视口宿主：窗口内右键须 0ms 原生直通远端系统
    static constexpr std::string_view kDedicatedRemoteVmExes[] = {
        "mstsc.exe",
        "msrdc.exe",
        "msrdcw.exe",
        "vmware-vmx.exe",
        "vmware-remotemks.exe",
        "vmware-view.exe",
        "virtualboxvm.exe",
        "vmconnect.exe",
        "parsec.exe",
        "moonlight.exe",
        "wfica32.exe",
        "cdviewer.exe",
        "qemu-system-x86_64.exe",
        "qemu-system-aarch64.exe",
    };
    for (const auto candidate : kDedicatedRemoteVmExes) {
        if (exeLower == candidate) {
            return true;
        }
    }

    // 综合管理控制台与远控客户端：最大化、全屏或占据显示器 >=85% 面积时视作沉浸会话窗口
    static constexpr std::string_view kHybridRemoteVmExes[] = {
        "vmware.exe",
        "virtualbox.exe",
        "anydesk.exe",
        "teamviewer.exe",
        "todesk.exe",
        "sunloginclient.exe",
    };
    bool matchedHybrid = false;
    for (const auto candidate : kHybridRemoteVmExes) {
        if (exeLower == candidate) {
            matchedHybrid = true;
            break;
        }
    }
    if (!matchedHybrid) {
        return false;
    }
    if (IsZoomed(rootHwnd) || tools3000::core::WinUtils::isWindowFullscreen(rootHwnd)) {
        return true;
    }
    RECT winRect{};
    if (!GetWindowRect(rootHwnd, &winRect)) {
        return false;
    }
    HMONITOR mon = MonitorFromWindow(rootHwnd, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{};
    mi.cbSize = sizeof(mi);
    if (!mon || !GetMonitorInfoW(mon, &mi)) {
        return false;
    }
    const int64_t winArea = static_cast<int64_t>((std::max)(0L, winRect.right - winRect.left)) *
                            static_cast<int64_t>((std::max)(0L, winRect.bottom - winRect.top));
    const int64_t monArea = static_cast<int64_t>((std::max)(1L, mi.rcMonitor.right - mi.rcMonitor.left)) *
                            static_cast<int64_t>((std::max)(1L, mi.rcMonitor.bottom - mi.rcMonitor.top));
    return winArea * 100 >= monArea * 85;
}

bool isTriggerDisabledInProfile(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& fallback,
    MouseEventType triggerDown,
    ScreenEdgeZone edgeZone) {
    if (!profile || edgeZone != ScreenEdgeZone::None) {
        return false;
    }
    const char* key = triggerKeyForDownEvent(triggerDown);
    if (!key || key[0] == '\0') {
        return false;
    }
    const TriggerModeState state = profile->getTriggerState(key);
    if (state == TriggerModeState::Disabled) {
        return true;
    }
    if (state == TriggerModeState::Enabled) {
        return false;
    }
    return fallback && profile->name() != "default" &&
           fallback->getTriggerState(key) == TriggerModeState::Disabled;
}

bool isProfileTriggerKeyEnabled(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& fallback,
    const char* key) {
    if (!key || key[0] == '\0') {
        return false;
    }
    if (profile) {
        const TriggerModeState st = profile->getTriggerState(key);
        if (st == TriggerModeState::Enabled) return true;
        if (st == TriggerModeState::Disabled) return false;
    }
    if (fallback && (!profile || profile->name() != "default")) {
        return fallback->getTriggerState(key) == TriggerModeState::Enabled;
    }
    return false;
}

bool isEdgeMiddleClickEnabledInProfile(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& fallback,
    ScreenEdgeZone edgeZone) {
    return isProfileTriggerKeyEnabled(profile, fallback, edgeMiddleClickTriggerKeyForZone(edgeZone));
}

bool isEdgeMiddleSlideEnabledInProfile(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& fallback,
    ScreenEdgeZone edgeZone) {
    if (edgeZone == ScreenEdgeZone::None) {
        return false;
    }
    if (isProfileTriggerKeyEnabled(profile, fallback, edgeSlideTriggerKeyForZone(edgeZone))) {
        return true;
    }
    if (edgeZone == ScreenEdgeZone::Top &&
        isProfileTriggerKeyEnabled(profile, fallback, "edge_top_middle")) {
        return true;
    }
    return false;
}

bool isEdgeMiddleClickOnlySession(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& fallback,
    MouseEventType triggerDown,
    ScreenEdgeZone edgeZone) {
    if (triggerDown != MouseEventType::MiddleDown || edgeZone == ScreenEdgeZone::None) {
        return false;
    }
    if (profile || fallback) {
        return isEdgeMiddleClickEnabledInProfile(profile, fallback, edgeZone) &&
               !isEdgeMiddleSlideEnabledInProfile(profile, fallback, edgeZone);
    }
    const uint32_t mask = MouseHook::instance().activeTriggerMask();
    return isEdgeMiddleClickAllowed(mask, edgeZone) && !isEdgeMiddleSlideAllowed(mask, edgeZone);
}

std::optional<GestureMapping> lookupExactEdgeClickMapping(
    const std::optional<GestureProfile>& profile,
    const std::optional<GestureProfile>& fallback,
    const std::string& fullCode) {
    // 统一走 Aitiy 分层覆盖单一事实源：应用显式启用覆写、应用显式禁用阻断不回退、未定义继承全局。
    return lookupProfileMapping(profile, fallback, fullCode);
}

bool matchesConfiguredExceptionRule(HWND target) {
    if (!target) {
        return false;
    }
    auto exceptions = tools3000::core::ConfigManager::instance().get<nlohmann::json>(
        "/gesture/exceptions", nlohmann::json::array());
    if (!exceptions.is_array() || exceptions.empty()) {
        return false;
    }
    const std::string exeName = tools3000::core::WinUtils::getProcessNameFromWindow(target);
    const std::string className = tools3000::core::WinUtils::wstringToUtf8(
        tools3000::core::WinUtils::getWindowClassName(target));
    const auto normalizedExe = tools3000::core::WinUtils::toLower(exeName);
    for (const auto& rule : exceptions) {
        if (!rule.is_object()) continue;
        const std::string ruleType = rule.value("type", "");
        const std::string ruleValue = rule.value("value", "");
        if (ruleType == "process" &&
            normalizedExe == tools3000::core::WinUtils::toLower(ruleValue)) {
            return true;
        }
        if (ruleType == "class" && className == ruleValue) {
            return true;
        }
    }
    return false;
}

bool isZhUiLanguage() noexcept {
    const auto lang = tools3000::core::UiI18n::getEffectiveLanguage();
    return lang == tools3000::core::UiLanguage::ZhCN ||
           lang == tools3000::core::UiLanguage::ZhTW;
}

bool isActiveRockerMapping(const std::optional<GestureMapping>& mapping) noexcept {
    return mapping.has_value() && mapping->enabled && mapping->action.type != ActionType::None;
}

bool hasNewlyActivatedRockerRule(
    const std::optional<GestureProfile>& previous,
    const GestureProfile& next) {
    for (const char* code : {kRockerCodeRightLeft, kRockerCodeLeftRight, kRockerCodeRightMiddle, kRockerCodeLeftMiddle}) {
        const auto prevMap = previous ? previous->findMapping(code) : std::nullopt;
        const auto nextMap = next.findMapping(code);
        if (!isActiveRockerMapping(nextMap)) {
            continue;
        }
        // 上升沿：之前未绑定或处于禁用/无动作态，或本次显式修改了该摇杆规则绑定的动作，
        // 则视为用户主动配置摇杆规则，自动开启双键摇杆总开关；若仅编辑同 Profile 下其他手势则不重开。
        if (!isActiveRockerMapping(prevMap) || prevMap->action.toJson() != nextMap->action.toJson()) {
            return true;
        }
    }
    return false;
}

std::string defaultScreenRecordBannerText() {
    const auto lang = tools3000::core::UiI18n::getEffectiveLanguage();
    if (lang == tools3000::core::UiLanguage::ZhTW) {
        return "螢幕錄製手勢中：在任意位置或螢幕邊緣繪製手勢 / 滾輪 / 雙鍵搖桿 · 按 Esc 取消";
    }
    if (lang == tools3000::core::UiLanguage::ZhCN) {
        return "屏幕录制手势中：在任意位置或屏幕边缘绘制手势 / 滚轮 / 双键摇杆 · 按 Esc 取消";
    }
    return "Screen Gesture Recording: Draw anywhere or use screen edges / wheel / rocker · Press Esc to cancel";
}

std::string formatDirectionArrowsSpaced(const std::vector<Direction>& dirs) {
    std::string out;
    for (size_t i = 0; i < dirs.size(); ++i) {
        if (i > 0) out += ' ';
        out += directionToArrow(dirs[i]);
    }
    return out;
}

}  // namespace

GestureEngine& GestureEngine::instance() {
    static GestureEngine inst;
    return inst;
}

GestureEngine::GestureEngine() {
    // 同步识别器默认最小段距离为 24px（单一事实源，与 m_minSegmentDistance 对齐）
    auto cfg = m_recognizer.config();
    cfg.minSegmentDistance = m_minSegmentDistance.load(std::memory_order_relaxed);
    m_recognizer.setConfig(cfg);
    m_pendingTrailPoints.reserve(64);

    // 创建默认 Profile 与特殊目标专属 Profile
    m_profiles["default"] = GestureProfile::createDefaultGlobal();
    m_profiles["browser"] = GestureProfile::createBrowserProfile();
    m_profiles["special_desktop"] = GestureProfile::createDesktopProfile();
    m_profiles["special_taskbar"] = GestureProfile::createTaskbarProfile();
    syncBrowserFallbackRuleState();
}

bool GestureEngine::start() {
    if (m_running.load(std::memory_order_acquire)) {
        return true;
    }
    tools3000::core::TraceId::Scope scope;
    // 保持全生命周期 1ms 系统时钟精度：经实机对比验证，在 CPU 100% 满载高压下，
    // 常驻 timeBeginPeriod(1) 是保障手势首帧 0 断线、与 WGestures 2 同级绝对跟手的关键防线。
    if (!m_timerPeriodActive) {
        m_timerPeriodActive = (timeBeginPeriod(1) == TIMERR_NOERROR);
    }
    SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS);

    if (!m_actionWorker.joinable()) {
        m_actionWorker = std::jthread(
            [this](std::stop_token token) { actionWorkerLoop(token); });
    }
    if (!m_contextWorker.joinable()) {
        m_contextWorker = std::jthread(
            [this](std::stop_token token) { contextWorkerLoop(token); });
    }
    if (!m_watchdogWorker.joinable()) {
        m_watchdogWorker = std::jthread(
            [this](std::stop_token token) { watchdogWorkerLoop(token); });
    }

    // 安装鼠标钩子与启动异步分发工作线程 (1000Hz 零阻塞无锁分发)
    auto& hook = MouseHook::instance();
    // 生产环境严禁注册同步回调，彻底切断 WH_MOUSE_LL 钩子线程上的双重派发与互斥锁竞争
    hook.setEventCallback(nullptr);
    hook.setFaultCallback([this]() { cancelActiveGesture(); });

    GestureDispatchWorker::instance().start();

    if (!hook.install()) {
        LOG_ERROR("手势引擎启动失败: 无法安装鼠标钩子");
        hook.setBypassHook(false);
        GestureDispatchWorker::instance().stop();
        if (m_watchdogWorker.joinable()) {
            m_watchdogWorker.request_stop();
            m_watchdogCv.notify_all();
            tools3000::core::joinWorkerWhilePumpingSentMessages(m_watchdogWorker);
        }
        if (m_actionWorker.joinable()) {
            m_actionWorker.request_stop();
            m_actionCv.notify_all();
            tools3000::core::joinWorkerWhilePumpingSentMessages(m_actionWorker);
        }
        if (m_contextWorker.joinable()) {
            m_contextWorker.request_stop();
            m_contextCv.notify_all();
            tools3000::core::joinWorkerWhilePumpingSentMessages(m_contextWorker);
        }
        if (m_timerPeriodActive) {
            timeEndPeriod(1);
            m_timerPeriodActive = false;
        }
        return false;
    }
    hook.setPaused(m_paused.load(std::memory_order_acquire) || !m_enabled.load(std::memory_order_acquire));
    hook.setBypassModifierCode(static_cast<uint8_t>(m_bypassModifier.load(std::memory_order_acquire)));
    hook.setScreenRecordActive(false);
    syncTriggerMask();
    refreshForegroundBypass();
    installForegroundWatch();

    // 初始化手势轨迹覆盖层
    auto& trail = GestureTrailOverlay::instance();
    if (!trail.initialize(GetModuleHandleW(nullptr))) {
        m_trailVisible = false;
        m_showActionHint = false;
        LOG_WARN("手势轨迹覆盖层不可用，手势识别与动作执行将继续运行");
    } else {
        trail.setDrawTrailLine(m_trailVisible.load());
        trail.setFadeEnabled(m_trailFadeEnabled.load());
        trail.setShowActionHint(m_showActionHint.load());
        trail.setHudPosition(m_hudPosition.load(std::memory_order_acquire));
    }

    m_state = GestureState::Idle;
    m_running.store(true, std::memory_order_release);
    const auto defaultProfile = getProfile("default");
    const auto browserProfile = getProfile("browser");
    LOG_INFO("手势引擎已启动, 默认Profile手势数={}, 浏览器Profile手势数={}",
             defaultProfile ? defaultProfile->getMappings().size() : 0,
             browserProfile ? browserProfile->getMappings().size() : 0);
    return true;
}

void GestureEngine::clearRockerAndSuffixSessionLocked() noexcept {
    m_leftHoldActive = false;
    m_leftHoldMovedTooFar = false;
    m_leftRockerSwallowRightUp = false;
    m_leftRockerSwallowMiddleUp = false;
    m_rightRockerSwallowLeftUp = false;
    m_rightRockerSwallowMiddleUp = false;
    m_suffixSwallowUpMask = 0;
}

void GestureEngine::stop() {
    {
        std::lock_guard lock(m_mutex);
        m_screenRecordOwnsRuntime = false;
        m_screenRecordSuppressRelease = false;
        m_screenRecordSuppressReleaseActive.store(false, std::memory_order_release);
        clearRockerAndSuffixSessionLocked();
    }
    if (m_screenRecordActive.load(std::memory_order_acquire)) {
        cancelScreenRecord("cancelled");
    }
    uninstallForegroundWatch();
    GestureDispatchWorker::instance().stop();
    auto& hook = MouseHook::instance();
    m_timedPauseUntilMs.store(0, std::memory_order_release);
    hook.setIgnoreNext(false);
    hook.setScreenRecordActive(false);
    hook.setRockerConfig(false, false, false, m_minSegmentDistance.load(std::memory_order_relaxed), false);
    hook.setBoundStrokeSuffixMask(StrokeSuffixMask::None);
    m_leftDoubleClickArmed.store(false, std::memory_order_release);
    hook.setLeftDoubleClickArmed(false);
    resetEmptySpaceDoubleClickState();
    hook.resetRockerStateForTesting();
    hook.setBypassHook(false);
    hook.setIsTracking(false);
    hook.setFaultCallback(nullptr);
    hook.setEventCallback(nullptr);
    hook.uninstall();
    if (m_watchdogWorker.joinable()) {
        m_watchdogWorker.request_stop();
        m_watchdogCv.notify_all();
        tools3000::core::joinWorkerWhilePumpingSentMessages(m_watchdogWorker);
    }
    if (m_actionWorker.joinable()) {
        m_actionWorker.request_stop();
        m_actionCv.notify_all();
        LOG_DEBUG("Gesture shutdown: waiting for action worker");
        tools3000::core::joinWorkerWhilePumpingSentMessages(m_actionWorker);
        LOG_DEBUG("Gesture shutdown: action worker stopped");
    }
    if (m_contextWorker.joinable()) {
        m_contextWorker.request_stop();
        m_contextCv.notify_all();
        tools3000::core::joinWorkerWhilePumpingSentMessages(m_contextWorker);
    }
    {
        std::lock_guard lock(m_actionMutex);
        m_actionQueue.clear();
    }
    {
        std::lock_guard lock(m_bypassEvalMutex);
        m_lastBypassEvalHwnd = nullptr;
        m_lastBypassEvalRect = {0, 0, 0, 0};
    }
    GestureTrailOverlay::instance().shutdown();
    m_state = GestureState::Idle;
    {
        std::lock_guard lock(m_integrityWarnMutex);
        m_warnedIntegrityPids.clear();
    }
    if (m_timerPeriodActive) {
        timeEndPeriod(1);
        m_timerPeriodActive = false;
    }
    m_running.store(false, std::memory_order_release);
    LOG_INFO("手势引擎已停止");
}

void CALLBACK GestureEngine::foregroundWinEventProc(
    HWINEVENTHOOK, DWORD event, HWND hwnd, LONG, LONG, DWORD, DWORD) {
    if (event != EVENT_SYSTEM_FOREGROUND || !hwnd) return;
    auto& inst = instance();
    inst.refreshForegroundBypass(hwnd);
    inst.inspectForegroundIntegrity(hwnd);
}

void GestureEngine::refreshForegroundBypass(HWND fgHwnd) {
    if (m_screenRecordActive.load(std::memory_order_acquire) ||
        m_screenRecordSuppressReleaseActive.load(std::memory_order_acquire)) {
        MouseHook::instance().setBypassHook(false);
        return;
    }
    if (!m_enabled.load(std::memory_order_acquire) ||
        m_paused.load(std::memory_order_acquire) ||
        m_recordingMode.load(std::memory_order_acquire)) {
        MouseHook::instance().setBypassHook(false);
        return;
    }

    // 无论当前是否存在常规前台窗口（或前台恰为自身透明浮层），均优先同步任务栏 0ms 放行态，
    // 确保设置页修改任务栏 Profile / ScopeRules 后立即可观测生效，不被无前台早退跳过。
    syncTaskbarBypass();

    HWND candidate = fgHwnd ? fgHwnd : GetForegroundWindow();
    if (!candidate || !IsWindow(candidate)) {
        MouseHook::instance().setBypassHook(false);
        syncRockerHookState();
        std::lock_guard lock(m_bypassEvalMutex);
        m_lastBypassEvalHwnd = nullptr;
        m_lastBypassEvalRect = {0, 0, 0, 0};
        return;
    }

    HWND root = GetAncestor(candidate, GA_ROOT);
    if (!root) {
        root = candidate;
    }

    wchar_t cls[256] = {};
    GetClassNameW(root, cls, 256);
    if (isGesturePassThroughClassName(cls)) {
        RECT passThroughRect{0, 0, 0, 0};
        GetWindowRect(root, &passThroughRect);
        std::lock_guard lock(m_bypassEvalMutex);
        m_lastBypassEvalHwnd = root;
        m_lastBypassEvalRect = passThroughRect;
        return;
    }

    bool bypass = false;
    uint32_t bypassButtonMask = 0;
    bool fullscreenBypass = false;
    bool bypassFromRemoteVm = false;
    std::optional<GestureProfile> resolvedProfileForRocker;

    if (isGestureExemptInteractiveClassName(cls)) {
        bypass = true;
        fullscreenBypass = true;
    } else {
        if (m_autoBypassFullscreen.load(std::memory_order_acquire)) {
            const bool isFullscreenSuspend = tools3000::core::WinUtils::shouldSuspendGesturesForWindow(root);
            const bool isRemoteVm = !hasExplicitUserProfile(root) && isRemoteOrVmClientWindow(root);
            if (isFullscreenSuspend || isRemoteVm) {
                bypass = true;
                fullscreenBypass = tools3000::core::WinUtils::isWindowFullscreen(root);
                bypassFromRemoteVm = isRemoteVm && !isFullscreenSuspend;
                if (isFullscreenSuspend && !hasExplicitUserProfile(root) &&
                    tools3000::core::WinUtils::classifyWindowScene(root) == tools3000::core::FullscreenScene::Game) {
                    MouseHook::instance().setRecentBypassedGameWindow(root);
                }
            }
        }
        if (!bypass && matchesConfiguredExceptionRule(root)) {
            bypass = true;
        }
        if (!bypass) {
            resolvedProfileForRocker = resolveProfile(root);
            if (!resolvedProfileForRocker.has_value()) {
                bypass = true;
            } else {
                const auto defaultProfile = getProfile("default");
                auto isDisabledKey = [&](const char* key) -> bool {
                    const TriggerModeState st = resolvedProfileForRocker->getTriggerState(key);
                    if (st == TriggerModeState::Disabled) return true;
                    if (st == TriggerModeState::Enabled) return false;
                    return defaultProfile && resolvedProfileForRocker->name() != "default" &&
                           defaultProfile->getTriggerState(key) == TriggerModeState::Disabled;
                };
                if (isDisabledKey("right"))    bypassButtonMask |= GestureTriggerMask::Right;
                if (isDisabledKey("middle"))   bypassButtonMask |= GestureTriggerMask::Middle;
                if (isDisabledKey("xbutton1")) bypassButtonMask |= GestureTriggerMask::X1;
                if (isDisabledKey("xbutton2")) bypassButtonMask |= GestureTriggerMask::X2;
                if (isDisabledKey("left"))     bypassButtonMask |= GestureTriggerMask::Left;
                if (isDisabledKey("edge_top_middle_click"))    bypassButtonMask |= GestureTriggerMask::EdgeTopMiddleClick;
                if (isDisabledKey("edge_bottom_middle_click")) bypassButtonMask |= GestureTriggerMask::EdgeBottomMiddleClick;
                if (isDisabledKey("edge_left_middle_click"))   bypassButtonMask |= GestureTriggerMask::EdgeLeftMiddleClick;
                if (isDisabledKey("edge_right_middle_click"))  bypassButtonMask |= GestureTriggerMask::EdgeRightMiddleClick;
            }
        }
    }

    RECT fgRect{0, 0, 0, 0};
    bool hasRect = false;
    if (bypassFromRemoteVm && !fullscreenBypass) {
        // 非全屏远控/虚拟机客户端仅放行客户区视口（保留顶部宿主机标题栏与边框可正常执行宿主机滚轮切桌面）
        RECT clientRc{};
        if (GetClientRect(root, &clientRc) && clientRc.right > clientRc.left && clientRc.bottom > clientRc.top) {
            POINT tl{clientRc.left, clientRc.top};
            POINT br{clientRc.right, clientRc.bottom};
            if (ClientToScreen(root, &tl) && ClientToScreen(root, &br)) {
                fgRect = {tl.x, tl.y, br.x, br.y};
                hasRect = (fgRect.right > fgRect.left) && (fgRect.bottom > fgRect.top);
            }
        }
    }
    if (!hasRect) {
        hasRect = (GetWindowRect(root, &fgRect) != FALSE) &&
                  (fgRect.right > fgRect.left) &&
                  (fgRect.bottom > fgRect.top);
    }
    const bool restrictToRect =
        (bypass || bypassButtonMask != 0) && !fullscreenBypass && hasRect &&
        (m_targetMode.load(std::memory_order_acquire) == GestureTargetMode::UnderPointer);

    // 远控/虚拟机窗口（含全屏连接态）允许已启用的屏幕极边独立滚轮（如顶边滚轮切虚拟桌面）安全逃生切回宿主机
    const bool allowEdgeWheel = bypass && isRemoteOrVmClientWindow(root) && !hasExplicitUserProfile(root);
    MouseHook::instance().setBypassStateMask(bypass, bypassButtonMask, restrictToRect, fgRect, allowEdgeWheel);

    // 仅在全屏/全局绕行或目标模式锁定前台且命中禁用/右键绕行时全局关闭摇杆钩子；
    // UnderPointer 局部窗口矩形绕行 (restrictToRect == true) 时，窗口内由 shouldBypassAtPoint 0ms 放行，
    // 窗口外与副屏普通窗口必须保持双键摇杆正常生效。
    const bool rockerGloballyBlocked =
        !restrictToRect && (bypass || ((bypassButtonMask & GestureTriggerMask::Right) != 0));
    syncRockerHookState(
        rockerGloballyBlocked ? std::nullopt : resolvedProfileForRocker,
        rockerGloballyBlocked);
    const size_t titleHash = m_scopeRules.hasTitleRules()
        ? std::hash<std::wstring>{}(tools3000::core::WinUtils::getWindowTitle(root))
        : 0;
    {
        std::lock_guard lock(m_bypassEvalMutex);
        m_lastBypassEvalHwnd = root;
        m_lastBypassEvalRect = fgRect;
        m_lastBypassEvalTitleHash = titleHash;
    }
}

void GestureEngine::installForegroundWatch() {
    auto install = [this]() {
        if (m_foregroundHook) return;
        m_foregroundHook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND,
            nullptr, &GestureEngine::foregroundWinEventProc,
            0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        if (!m_foregroundHook) {
            LOG_WARN("无法监视前台窗口，高完整性窗口将不会提示手势不可用");
            return;
        }
        if (HWND fg = GetForegroundWindow()) {
            refreshForegroundBypass(fg);
            inspectForegroundIntegrity(fg);
        }
    };
    auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
    if (dispatcher.isOwnerThread()) {
        install();
        return;
    }
    if (!dispatcher.post(std::move(install))) {
        LOG_WARN("无法在主线程安装前台窗口监视");
    }
}

void GestureEngine::uninstallForegroundWatch() {
    auto uninstall = [this]() {
        if (!m_foregroundHook) return;
        UnhookWinEvent(m_foregroundHook);
        m_foregroundHook = nullptr;
    };
    auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
    if (dispatcher.isOwnerThread()) {
        uninstall();
        return;
    }
    dispatcher.post(std::move(uninstall));
}

void GestureEngine::inspectForegroundIntegrity(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd)) return;
    // 当前进程已处于管理员提权态时，WH_MOUSE_LL 天然可观测高完整性窗口，直接零 OpenProcess 退出，
    // 彻底避免每次前台切窗（尤其是启动瞬间前台为 explorer.exe 时）对目标进程执行无意义句柄/令牌查询
    if (tools3000::core::WinUtils::isCurrentProcessElevated()) return;

    wchar_t cls[256] = {};
    GetClassNameW(hwnd, cls, 256);
    if (isTools3000UiClassName(cls) || isGesturePassThroughClassName(cls)) return;

    const auto access = tools3000::core::WinUtils::queryWindowProcessAccess(hwnd);
    const auto rel = classifyProcessIntegrityQuery(
        access.queryLimitedOk,
        access.queryInformationOk,
        access.tokenQueryOk,
        access.tokenElevated,
        tools3000::core::WinUtils::isCurrentProcessElevated());
    if (!shouldWarnGestureIntegrityBlocked(rel, false)) return;

    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (!pid) return;
    {
        std::lock_guard lock(m_integrityWarnMutex);
        if (!m_warnedIntegrityPids.insert(pid).second) return;
    }

    LOG_WARN("前台窗口完整性更高，低完整性 WH_MOUSE_LL 收不到事件: hwnd=0x{:X} class={} pid={}",
             reinterpret_cast<uintptr_t>(hwnd),
             tools3000::core::WinUtils::wstringToUtf8(cls),
             pid);

    const wchar_t* message = tools3000::core::UiI18n::trWCstr(
        L"当前窗口权限更高，鼠标手势无法作用。请在设置里以管理员身份重启 Tools3000。",
        L"This window runs at a higher privilege level, so mouse gestures cannot observe it. Restart Tools3000 as administrator from Settings.");
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{message});
}

bool GestureEngine::setEnabled(bool enabled, bool manageRuntime) {
    if (!enabled && m_screenRecordActive.load(std::memory_order_acquire)) {
        {
            std::lock_guard lock(m_mutex);
            m_screenRecordOwnsRuntime = false;
        }
        cancelScreenRecord("cancelled");
    }
    m_enabled.store(enabled, std::memory_order_release);
    m_paused.store(false, std::memory_order_release);
    m_timedPauseUntilMs.store(0, std::memory_order_release);
    if (!enabled) {
        MouseHook::instance().setIgnoreNext(false);
        MouseHook::instance().setPaused(true);
        MouseHook::instance().setBypassHook(false);
        {
            std::lock_guard lock(m_mutex);
            if (m_state.load(std::memory_order_relaxed) == GestureState::Tracking) {
                cancelTracking();
            }
            clearRockerAndSuffixSessionLocked();
        }
        if (manageRuntime && m_running.load(std::memory_order_acquire)) {
            stop();
        } else {
            GestureTrailOverlay::instance().hide();
            GestureTrailOverlay::instance().releaseD2DResources();
        }
        tools3000::core::EventBus::instance().publish(tools3000::core::GesturePauseChangedEvent{true});
        LOG_INFO("GestureEngine master enabled state updated: enabled=false");
        return true;
    }

    if (manageRuntime && !m_running.load(std::memory_order_acquire)) {
        if (!start()) {
            m_enabled.store(false, std::memory_order_release);
            MouseHook::instance().setPaused(true);
            tools3000::core::EventBus::instance().publish(tools3000::core::GesturePauseChangedEvent{true});
            return false;
        }
    }
    clearReinjectCircuitBreaker();
    if (!m_screenRecordActive.load(std::memory_order_acquire) &&
        !m_screenRecordSuppressReleaseActive.load(std::memory_order_acquire)) {
        MouseHook::instance().setPaused(m_recordingMode.load(std::memory_order_acquire));
        refreshForegroundBypass();
    }
    tools3000::core::EventBus::instance().publish(tools3000::core::GesturePauseChangedEvent{false});
    LOG_INFO("GestureEngine master enabled state updated: enabled=true");
    return true;
}

bool GestureEngine::setPaused(bool paused) {
    if (!paused) {
        m_timedPauseUntilMs.store(0, std::memory_order_release);
    }
    const bool previous = m_paused.exchange(paused);
    const bool changed = previous != paused;
    const bool effectivePaused = paused || !m_enabled.load(std::memory_order_acquire);
    const bool inScreenRecord =
        m_screenRecordActive.load(std::memory_order_acquire) ||
        m_screenRecordSuppressReleaseActive.load(std::memory_order_acquire);
    if (!inScreenRecord) {
        MouseHook::instance().setPaused(effectivePaused || m_recordingMode.load(std::memory_order_acquire));
    }
    if (!changed) {
        if (!paused && !effectivePaused) {
            clearReinjectCircuitBreaker();
        }
        tools3000::core::EventBus::instance().publish(tools3000::core::GesturePauseChangedEvent{effectivePaused});
        return true;
    }

    PauseChangedCallback callback;
    {
        std::lock_guard lock(m_callbackMutex);
        callback = m_pauseChangedCallback;
    }
    if (callback) {
        const bool prevEffective = previous || !m_enabled.load(std::memory_order_acquire);
        try {
            if (!callback(paused)) {
                m_paused = previous;
                if (!inScreenRecord) {
                    MouseHook::instance().setPaused(prevEffective || m_recordingMode.load(std::memory_order_acquire));
                }
                LOG_ERROR("手势暂停状态持久化失败，已回滚: paused={}", previous);
                return false;
            }
        } catch (const std::exception& e) {
            m_paused = previous;
            if (!inScreenRecord) {
                MouseHook::instance().setPaused(prevEffective || m_recordingMode.load(std::memory_order_acquire));
            }
            LOG_ERROR("手势暂停状态回调异常，已回滚: {}", e.what());
            return false;
        } catch (...) {
            m_paused = previous;
            if (!inScreenRecord) {
                MouseHook::instance().setPaused(prevEffective || m_recordingMode.load(std::memory_order_acquire));
            }
            LOG_ERROR("手势暂停状态回调发生未知异常，已回滚");
            return false;
        }
    }
    if (!inScreenRecord) {
        if (effectivePaused) {
            MouseHook::instance().setBypassHook(false);
            {
                std::lock_guard lock(m_mutex);
                if (m_state.load(std::memory_order_relaxed) == GestureState::Tracking) {
                    cancelTracking();
                }
                clearRockerAndSuffixSessionLocked();
            }
            // 深度释放手势全屏位图与 D2D 渲染资源
            GestureTrailOverlay::instance().hide();
            GestureTrailOverlay::instance().releaseD2DResources();
        } else {
            clearReinjectCircuitBreaker();
            refreshForegroundBypass();
        }
    }
    tools3000::core::EventBus::instance().publish(tools3000::core::GesturePauseChangedEvent{effectivePaused});
    LOG_INFO("手势引擎暂停状态: paused={}", paused);
    return true;
}

void GestureEngine::setRecordingMode(bool recording) {
    if (recording && m_screenRecordActive.load(std::memory_order_acquire)) {
        cancelScreenRecord("cancelled");
    }
    m_recordingMode.store(recording, std::memory_order_release);
    const bool inScreenRecord =
        m_screenRecordActive.load(std::memory_order_acquire) ||
        m_screenRecordSuppressReleaseActive.load(std::memory_order_acquire);
    if (!inScreenRecord) {
        MouseHook::instance().setPaused(
            recording || !m_enabled.load(std::memory_order_acquire) || m_paused.load(std::memory_order_acquire));
        if (recording) {
            MouseHook::instance().setBypassHook(false);
            std::lock_guard lock(m_mutex);
            if (m_state.load(std::memory_order_relaxed) == GestureState::Tracking) {
                cancelTracking();
            }
            GestureTrailOverlay::instance().hide();
            GestureTrailOverlay::instance().releaseD2DResources();
        } else {
            clearReinjectCircuitBreaker();
            refreshForegroundBypass();
        }
    }
    LOG_INFO("手势引擎录制模式更新: recording={}", recording);
}

ScreenRecordResult GestureEngine::buildScreenRecordResult(
    ScreenEdgeZone edgeZone,
    uint8_t modifiers,
    MouseEventType triggerDown,
    std::string_view bareCode) {
    ScreenRecordResult res;
    if (bareCode == kRockerCodeRightLeft ||
        bareCode == kRockerCodeLeftRight ||
        bareCode == kRockerCodeRightMiddle ||
        bareCode == kRockerCodeLeftMiddle) {
        const bool isRightLeft = (bareCode == kRockerCodeRightLeft);
        const bool isRightMiddle = (bareCode == kRockerCodeRightMiddle);
        const bool isLeftMiddle = (bareCode == kRockerCodeLeftMiddle);
        res.code = isRightLeft ? kRockerCodeRightLeft
                               : (isRightMiddle ? kRockerCodeRightMiddle
                                                : (isLeftMiddle ? kRockerCodeLeftMiddle : kRockerCodeLeftRight));
        res.bareCode = res.code;
        res.edge = "none";
        res.triggerButton = (isRightLeft || isRightMiddle) ? "right" : "left";
        res.isClick = true;
        const auto lang = tools3000::core::UiI18n::getEffectiveLanguage();
        if (lang == tools3000::core::UiLanguage::ZhTW) {
            res.label = isRightLeft ? "按住右鍵 · 點左鍵"
                                    : (isRightMiddle ? "按住右鍵 · 點中鍵"
                                                     : (isLeftMiddle ? "按住左鍵 · 點中鍵" : "按住左鍵 · 點右鍵"));
        } else if (lang == tools3000::core::UiLanguage::ZhCN) {
            res.label = isRightLeft ? "按住右键 · 点左键"
                                    : (isRightMiddle ? "按住右键 · 点中键"
                                                     : (isLeftMiddle ? "按住左键 · 点中键" : "按住左键 · 点右键"));
        } else {
            res.label = isRightLeft ? "Hold Right · Left Click"
                                    : (isRightMiddle ? "Hold Right · Middle Click"
                                                     : (isLeftMiddle ? "Hold Left · Middle Click" : "Hold Left · Right Click"));
        }
        return res;
    }

    res.bareCode = std::string(bareCode);
    res.code = formatFullGestureCode(edgeZone, modifiers, triggerDown, bareCode);
    res.edge = screenEdgeToString(edgeZone);
    res.triggerButton = triggerDownToString(triggerDown);
    res.hasCtrl = (modifiers & MOUSE_MOD_CTRL) != 0;
    res.hasAlt = (modifiers & MOUSE_MOD_ALT) != 0;
    res.hasShift = (modifiers & MOUSE_MOD_SHIFT) != 0;
    res.isWheel = (bareCode == "WheelUp" || bareCode == "WheelDown");
    res.isClick = (bareCode == "Click");

    const bool zh = isZhUiLanguage();
    std::vector<std::string> parts;
    parts.reserve(4);

    if (edgeZone == ScreenEdgeZone::Top)         parts.push_back(zh ? "上边缘" : "Top Edge");
    else if (edgeZone == ScreenEdgeZone::Bottom) parts.push_back(zh ? "下边缘" : "Bottom Edge");
    else if (edgeZone == ScreenEdgeZone::Left)   parts.push_back(zh ? "左边缘" : "Left Edge");
    else if (edgeZone == ScreenEdgeZone::Right)  parts.push_back(zh ? "右边缘" : "Right Edge");

    std::string modStr;
    if (res.hasCtrl)  modStr += "Ctrl";
    if (res.hasAlt)   modStr += (modStr.empty() ? "Alt" : "+Alt");
    if (res.hasShift) modStr += (modStr.empty() ? "Shift" : "+Shift");
    if (!modStr.empty()) {
        parts.push_back(std::move(modStr));
    }

    if (triggerDown == MouseEventType::MiddleDown) {
        parts.push_back(zh ? "中键" : "Middle");
    } else if (triggerDown == MouseEventType::X1Down) {
        parts.push_back(zh ? "侧键1" : "X1");
    } else if (triggerDown == MouseEventType::X2Down) {
        parts.push_back(zh ? "侧键2" : "X2");
    } else if (triggerDown == MouseEventType::LeftDown) {
        parts.push_back(zh ? "左键" : "Left");
    } else if (triggerDown == MouseEventType::RightDown && res.isWheel && edgeZone == ScreenEdgeZone::None) {
        parts.push_back(zh ? "右键" : "Right");
    }

    if (bareCode == "WheelUp") {
        parts.push_back(zh ? "滚轮上" : "Wheel Up");
    } else if (bareCode == "WheelDown") {
        parts.push_back(zh ? "滚轮下" : "Wheel Down");
    } else if (bareCode == "Click") {
        parts.push_back(zh ? "单击" : "Click");
    } else {
        std::string_view trackPart;
        const std::string_view strokeSuffix = extractStrokeSuffixFromCode(bareCode, trackPart);
        const std::string trackStr(strokeSuffix.empty() ? bareCode : trackPart);
        const auto dirs = codeToDirections(trackStr);
        const std::string arrows = formatDirectionArrowsSpaced(dirs);
        std::string trackDisp = arrows.empty() ? trackStr : arrows;
        if (!strokeSuffix.empty()) {
            const char* suffixLabel = strokeSuffixDisplayLabel(strokeSuffix, zh);
            if (suffixLabel[0] != '\0') {
                trackDisp += " + ";
                trackDisp += suffixLabel;
            }
        }
        parts.push_back(std::move(trackDisp));
    }

    for (size_t i = 0; i < parts.size(); ++i) {
        if (i > 0) res.label += " · ";
        res.label += parts[i];
    }
    return res;
}

bool GestureEngine::startScreenRecord(
    ScreenRecordCallback onCaptured,
    ScreenRecordCancelCallback onCancelled,
    const ScreenRecordOptions& options) {
    uint32_t effectiveMask = options.allowedTriggerMask;
    if (effectiveMask == GestureTriggerMask::None) {
        effectiveMask = ScreenRecordOptions::kDefaultAllowedTriggerMask;
    }

    std::string effectiveHint = options.hintText;
    if (effectiveHint.empty()) {
        effectiveHint = defaultScreenRecordBannerText();
    }

    {
        std::lock_guard lock(m_mutex);
        if (m_state.load(std::memory_order_relaxed) == GestureState::Tracking) {
            cancelTracking();
        }
        m_screenRecordSuppressRelease = false;
        m_screenRecordSuppressReleaseActive.store(false, std::memory_order_release);
        clearRockerAndSuffixSessionLocked();

        m_screenRecordOptions = options;
        m_screenRecordOptions.allowedTriggerMask = effectiveMask;
        m_screenRecordOptions.hintText = effectiveHint;
        if (options.ownsTemporaryRuntime) {
            m_screenRecordOwnsRuntime = true;
        }

        const auto now = std::chrono::steady_clock::now();
        m_screenRecordStartTime = now;
        m_screenRecordLastActivityTime = now;
        m_screenRecordEscWasDownOnStart =
            options.watchEscapeKey && ((GetAsyncKeyState(VK_ESCAPE) & 0x8000) != 0);

        {
            std::lock_guard cbLock(m_callbackMutex);
            m_screenRecordCallback = std::move(onCaptured);
            m_screenRecordCancelCallback = std::move(onCancelled);
        }

        m_screenRecordActive.store(true, std::memory_order_release);

        auto& hook = MouseHook::instance();
        hook.resetTriggerState();
        hook.setRockerDragThreshold(m_minSegmentDistance.load(std::memory_order_relaxed));
        hook.setScreenRecordActive(true);
        hook.setBypassHook(false);
        hook.setTaskbarBypassState(false, false, false);
        hook.setDesktopBypassState(false, false, false);
        hook.setTriggerMode(TriggerMode::All);
        hook.setActiveTriggerMask(effectiveMask);
        hook.setPaused(false);

        if (GestureTrailOverlay::instance().isInitialized()) {
            GestureTrailOverlay::instance().setScreenRecordBanner(effectiveHint);
        }
    }

    m_watchdogCv.notify_all();
    LOG_INFO("屏幕手势录制已启动: mask=0x{:08X}, timeoutMs={}", effectiveMask, options.timeoutMs);
    return true;
}

bool GestureEngine::cancelScreenRecord(const std::string& reason) {
    ScreenRecordCancelCallback cancelCb;
    {
        std::lock_guard lock(m_mutex);
        const bool wasActive = m_screenRecordActive.exchange(false, std::memory_order_acq_rel);
        if (!wasActive) {
            if (m_screenRecordSuppressRelease) {
                cancelTracking();
                clearRockerAndSuffixSessionLocked();
                m_screenRecordSuppressRelease = false;
                m_screenRecordSuppressReleaseActive.store(false, std::memory_order_release);
                restoreStateAfterScreenRecordLocked();
            }
            return false;
        }

        clearRockerAndSuffixSessionLocked();
        m_screenRecordSuppressRelease = false;
        m_screenRecordSuppressReleaseActive.store(false, std::memory_order_release);
        if (m_state.load(std::memory_order_relaxed) == GestureState::Tracking) {
            cancelTracking();
        } else {
            MouseHook::instance().resetTriggerState();
        }

        {
            std::lock_guard cbLock(m_callbackMutex);
            cancelCb = std::move(m_screenRecordCancelCallback);
            m_screenRecordCallback = nullptr;
            m_screenRecordCancelCallback = nullptr;
        }

        if (GestureTrailOverlay::instance().isInitialized()) {
            GestureTrailOverlay::instance().setScreenRecordBanner("");
        }

        restoreStateAfterScreenRecordLocked();
    }

    LOG_INFO("屏幕手势录制已取消: reason={}", reason);
    if (cancelCb) {
        try {
            cancelCb(reason);
        } catch (const std::exception& e) {
            LOG_ERROR("GestureEngine: screen record cancel callback threw exception: {}", e.what());
        } catch (...) {
            LOG_ERROR("GestureEngine: screen record cancel callback threw unknown exception");
        }
    }
    return true;
}

void GestureEngine::restoreStateAfterScreenRecordLocked() {
    const bool effectivePaused =
        !m_enabled.load(std::memory_order_acquire) ||
        m_paused.load(std::memory_order_acquire) ||
        m_recordingMode.load(std::memory_order_acquire);
    MouseHook::instance().setScreenRecordActive(false);
    MouseHook::instance().setBypassModifierCode(
        static_cast<uint8_t>(m_bypassModifier.load(std::memory_order_acquire)));
    MouseHook::instance().setPaused(effectivePaused);
    syncTriggerMask();
    refreshForegroundBypass();

    if (m_screenRecordOwnsRuntime) {
        m_screenRecordOwnsRuntime = false;
        if (!m_enabled.load(std::memory_order_acquire) && m_running.load(std::memory_order_acquire)) {
            tools3000::core::MainThreadDispatcher::instance().postDeferred([this]() {
                if (!m_screenRecordActive.load(std::memory_order_acquire) &&
                    !m_screenRecordSuppressReleaseActive.load(std::memory_order_acquire) &&
                    !m_enabled.load(std::memory_order_acquire) &&
                    m_running.load(std::memory_order_acquire)) {
                    stop();
                }
            });
        }
    }
}

void GestureEngine::clearTrackingSessionFieldsLocked() {
    m_wheelExecutedDuringTracking = false;
    m_rockerExecutedDuringTracking = false;
    m_suffixExecutedDuringTracking = false;
    m_instantExecutedDuringTracking = false;
    m_pauseCanceledDuringTracking = false;
    m_speechlessShownDuringTracking = false;
    m_pauseAnchorPt = {0, 0};
    m_pauseAnchorTime = {};
    m_hasMovedBeyondThreshold = false;
    m_trailOverlayActivated = false;
    m_pendingTrailPoints.clear();
    m_gestureConsumed = false;
    m_activeDownWasSuppressed = false;
    m_observedPhysicalTriggerDown = false;
    m_enteredHigherIntegrityDuringTracking = false;
    m_activeProfile.reset();
    m_fallbackProfile.reset();
    m_lastRecognizedDirections.clear();
    m_lastLiveCode.clear();
    m_liveHeldLabel.clear();
    m_liveHadMatch = false;
    m_liveMatchTick = 0;
    m_hasLiveEvalPt = false;
    m_lastLiveEvalPt = {0, 0};
    m_cachedLiveEval = {};
    m_cachedScribbleCanceled = false;
    m_trackingDpiScale = 1.0;
    m_compiledShapeReady = false;
    m_compiledShapePrefix.clear();
    m_compiledHasBareFallback = false;
    m_compiledPrimaryShapes.clear();
    m_compiledBareShapes.clear();
    m_compiledPrimaryNamedShapes.clear();
    m_compiledBareNamedShapes.clear();
    m_profileResolvedLocally = false;
    m_gestureStartWindow = nullptr;
    m_previousForeground = nullptr;
    m_activeTriggerDown = MouseEventType::Move;
    m_activeTriggerUp = MouseEventType::Move;
    m_gestureEdgeZone = ScreenEdgeZone::None;
    m_gestureModifiers = 0;
    m_contextResolved.store(false, std::memory_order_release);
    m_contextEpoch.fetch_add(1, std::memory_order_relaxed);
}

void GestureEngine::cancelScreenRecordStrokeLocked() {
    MouseHook::instance().resetTriggerState();
    m_recognizer.reset();
    clearTrackingSessionFieldsLocked();
    m_state = GestureState::Idle;
    if (GestureTrailOverlay::instance().isInitialized()) {
        GestureTrailOverlay::instance().clearTrailForScreenRecord();
    }
}

void GestureEngine::completeScreenRecordLocked(
    const ScreenRecordResult& result,
    bool keepSuppressRelease,
    std::function<void()>& deferredCallback) {
    m_screenRecordActive.store(false, std::memory_order_release);

    ScreenRecordCallback cb;
    {
        std::lock_guard cbLock(m_callbackMutex);
        cb = std::move(m_screenRecordCallback);
        m_screenRecordCallback = nullptr;
        m_screenRecordCancelCallback = nullptr;
    }

    if (GestureTrailOverlay::instance().isInitialized()) {
        auto& trail = GestureTrailOverlay::instance();
        if (keepSuppressRelease) {
            trail.showStandaloneToast(result.label, 480);
        } else {
            trail.finishScreenRecordBanner(result.label);
        }
    }

    if (keepSuppressRelease) {
        m_screenRecordSuppressRelease = true;
        m_screenRecordSuppressReleaseActive.store(true, std::memory_order_release);
        m_screenRecordSuppressSince = std::chrono::steady_clock::now();
    } else {
        m_screenRecordSuppressRelease = false;
        m_screenRecordSuppressReleaseActive.store(false, std::memory_order_release);
        restoreStateAfterScreenRecordLocked();
    }

    LOG_INFO("屏幕手势录制捕获成功: code={}, trigger={}, edge={}",
             result.code, result.triggerButton, result.edge);

    if (cb) {
        deferredCallback = [cb = std::move(cb), result]() {
            try {
                cb(result);
            } catch (const std::exception& e) {
                LOG_ERROR("GestureEngine: screen record callback threw exception: {}", e.what());
            } catch (...) {
                LOG_ERROR("GestureEngine: screen record callback threw unknown exception");
            }
        };
    }
}

void GestureEngine::updateScreenRecordTrackingLocked(const MouseEvent& event) {
    const auto now = std::chrono::steady_clock::now();
    if (checkMissedPhysicalReleaseLocked(now, true)) {
        LOG_DEBUG("Gesture screen-record move detected missed physical release; resetting current stroke");
        cancelScreenRecordStrokeLocked();
        return;
    }
    m_lastHookEventTime = now;

    const int64_t startDx = static_cast<int64_t>(event.position.x) - static_cast<int64_t>(m_gestureStartPt.x);
    const int64_t startDy = static_cast<int64_t>(event.position.y) - static_cast<int64_t>(m_gestureStartPt.y);
    const double scaledMinSegPx = m_recognizer.scaledMinSegmentDistancePx();
    const double startDistSq = static_cast<double>(startDx * startDx + startDy * startDy);
    if (!m_hasMovedBeyondThreshold && (startDistSq >= scaledMinSegPx * scaledMinSegPx)) {
        m_hasMovedBeyondThreshold = true;
        m_screenRecordLastActivityTime = now;
    } else if (m_hasMovedBeyondThreshold &&
               hasMovedBeyondPauseAnchor(event.position.x, event.position.y,
                                         m_pauseAnchorPt.x, m_pauseAnchorPt.y,
                                         kPauseCancelJitterRadiusSq)) {
        m_pauseAnchorPt = {event.position.x, event.position.y};
        m_screenRecordLastActivityTime = now;
    }

    m_recognizer.addPoint(event.position.x, event.position.y);

    const int64_t evalDx = static_cast<int64_t>(event.position.x) - static_cast<int64_t>(m_lastLiveEvalPt.x);
    const int64_t evalDy = static_cast<int64_t>(event.position.y) - static_cast<int64_t>(m_lastLiveEvalPt.y);
    const int64_t evalRadiusPx = (std::max<int64_t>)(6, static_cast<int64_t>(std::llround(6.0 * m_trackingDpiScale)));
    const int64_t evalRadiusSq = evalRadiusPx * evalRadiusPx;
    const auto evalElapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(now - m_lastLiveEvalTime).count();
    const bool needEval = !m_hasLiveEvalPt ||
                          (evalDx * evalDx + evalDy * evalDy >= evalRadiusSq) ||
                          (evalElapsedMs >= 25);

    if (needEval) {
        m_hasLiveEvalPt = true;
        m_lastLiveEvalPt = {event.position.x, event.position.y};
        m_lastLiveEvalTime = now;
        m_cachedLiveEval = m_recognizer.currentEvaluation();
        if (!m_cachedLiveEval.directions.empty() && !m_hasMovedBeyondThreshold) {
            m_hasMovedBeyondThreshold = true;
            m_screenRecordLastActivityTime = now;
        }
        m_cachedScribbleCanceled = m_hasMovedBeyondThreshold && m_recognizer.isScribbleCanceled();
    }

    const bool overlayReady = GestureTrailOverlay::instance().isInitialized();
    if (!m_hasMovedBeyondThreshold) {
        if (overlayReady && m_pendingTrailPoints.size() < 128) {
            if (m_pendingTrailPoints.empty()) {
                m_pendingTrailPoints.push_back({event.position.x, event.position.y});
            } else {
                const auto& prevPt = m_pendingTrailPoints.back();
                const int pdx = event.position.x - prevPt.x;
                const int pdy = event.position.y - prevPt.y;
                if (pdx * pdx + pdy * pdy >= 4) {
                    m_pendingTrailPoints.push_back({event.position.x, event.position.y});
                }
            }
        }
        return;
    }

    if (overlayReady) {
        if (!m_trailOverlayActivated) {
            activateOverlayIfNeededLocked(false);
        }
        auto& trail = GestureTrailOverlay::instance();
        if (m_trailOverlayActivated) {
            trail.addPoint(static_cast<float>(event.position.x), static_cast<float>(event.position.y));
            const bool zh = isZhUiLanguage();
            if (m_cachedScribbleCanceled) {
                trail.setRecognized(false);
                trail.setLiveAction(zh
                    ? "已取消本笔，松手后可重画 · 按 Esc 退出"
                    : "Stroke cancelled, release to retry · Press Esc to cancel");
            } else {
                trail.setRecognized(true);
                const std::string& bareCode = m_cachedLiveEval.code;
                if (!bareCode.empty() && bareCode != m_lastLiveCode) {
                    m_lastLiveCode = bareCode;
                    m_lastRecognizedDirections = m_cachedLiveEval.directions;
                    const auto preview = buildScreenRecordResult(
                        m_gestureEdgeZone, m_gestureModifiers, m_activeTriggerDown, bareCode);
                    trail.setLiveAction(zh
                        ? ("录制中: " + preview.label + " · 松手确认")
                        : ("Recording: " + preview.label + " · Release to confirm"));
                }
            }
        }
    }
}

void GestureEngine::endScreenRecordTrackingLocked(
    const MouseEvent& event,
    std::function<void()>& deferredCallback) {
    MouseHook::instance().resetTriggerState(/*preserveHeldAuxiliarySwallow=*/true);

    const MouseEventType triggerSnap = m_activeTriggerDown;
    const POINT startPt = m_gestureStartPt;
    const uint8_t gestureModsSnap = m_gestureModifiers;
    const ScreenEdgeZone edgeZoneSnap = m_gestureEdgeZone;
    const bool movedBeyondThresholdSnap = m_hasMovedBeyondThreshold;

    const int64_t endDx = static_cast<int64_t>(event.position.x) - static_cast<int64_t>(startPt.x);
    const int64_t endDy = static_cast<int64_t>(event.position.y) - static_cast<int64_t>(startPt.y);
    const double scaledMinSegPx = m_recognizer.scaledMinSegmentDistancePx();
    const bool exceededThreshold = movedBeyondThresholdSnap ||
                                   (static_cast<double>(endDx * endDx + endDy * endDy) >= scaledMinSegPx * scaledMinSegPx);

    m_recognizer.addPoint(event.position.x, event.position.y);
    const bool scribbleCanceled = m_recognizer.isScribbleCanceled();
    auto result = m_recognizer.finalize();
    const bool hasValidResult = result && result->isValid();

    clearTrackingSessionFieldsLocked();
    m_state = GestureState::Idle;

    // 1. 有效方向笔画捕获（绝不执行任何动作，绝不补发右键菜单）
    if (hasValidResult && !scribbleCanceled) {
        const auto captured = buildScreenRecordResult(
            edgeZoneSnap, gestureModsSnap, triggerSnap, result->code);
        completeScreenRecordLocked(captured, false, deferredCallback);
        return;
    }

    // 2. 中键单击捕获（支持屏幕四边缘中键单击以及非边缘普通 Middle+Click，严格对齐 GESTURE_CODE_PATTERN）
    if (!exceededThreshold && !scribbleCanceled &&
        triggerSnap == MouseEventType::MiddleDown) {
        const bool allowedEdgeMiddleClick =
            (edgeZoneSnap != ScreenEdgeZone::None) &&
            isEdgeMiddleClickAllowed(m_screenRecordOptions.allowedTriggerMask, edgeZoneSnap);
        const bool allowedPlainMiddleClick =
            (edgeZoneSnap == ScreenEdgeZone::None) &&
            ((m_screenRecordOptions.allowedTriggerMask & GestureTriggerMask::Middle) != 0);
        if (allowedEdgeMiddleClick || allowedPlainMiddleClick) {
            const auto captured = buildScreenRecordResult(
                edgeZoneSnap, gestureModsSnap, MouseEventType::MiddleDown, "Click");
            completeScreenRecordLocked(captured, false, deferredCallback);
            return;
        }
    }

    // 3. 未超过阈值或涂抹取消：清空当前笔轨迹，继续保持录制等待态与顶部提示横幅，绝不补发点击弹出菜单
    if (GestureTrailOverlay::instance().isInitialized()) {
        GestureTrailOverlay::instance().clearTrailForScreenRecord();
    }
    LOG_DEBUG("Gesture screen-record stroke ignored (too short or scribbled); awaiting next input");
}

void GestureEngine::setPauseChangedCallback(PauseChangedCallback callback) {
    std::lock_guard lock(m_callbackMutex);
    m_pauseChangedCallback = std::move(callback);
}

void GestureEngine::setTriggerButton(const std::string& button) {
    TriggerMode configured = TriggerMode::RightOnly;
    if (button == "middle") {
        m_triggerDown = MouseEventType::MiddleDown;
        m_triggerUp = MouseEventType::MiddleUp;
        configured = TriggerMode::MiddleOnly;
    } else if (button == "x1") {
        m_triggerDown = MouseEventType::X1Down;
        m_triggerUp = MouseEventType::X1Up;
        configured = TriggerMode::X1Only;
    } else if (button == "x2") {
        m_triggerDown = MouseEventType::X2Down;
        m_triggerUp = MouseEventType::X2Up;
        configured = TriggerMode::X2Only;
    } else if (button == "both" || button == "all") {
        m_triggerDown = MouseEventType::RightDown;
        m_triggerUp = MouseEventType::RightUp;
        configured = TriggerMode::All;
    } else {
        m_triggerDown = MouseEventType::RightDown;
        m_triggerUp = MouseEventType::RightUp;
        configured = TriggerMode::RightOnly;
    }
    m_configuredTriggerMode.store(configured, std::memory_order_release);
    MouseHook::instance().setTriggerMode(configured);
    syncTriggerMask();
    LOG_INFO("手势触发按钮已设置: {}", triggerButton());
}

std::string GestureEngine::triggerButton() const {
    const auto mode = m_configuredTriggerMode.load(std::memory_order_acquire);
    if (mode == TriggerMode::All || mode == TriggerMode::Both) return "all";
    if (mode == TriggerMode::MiddleOnly) return "middle";
    if (mode == TriggerMode::X1Only) return "x1";
    if (mode == TriggerMode::X2Only) return "x2";
    return "right";
}

void GestureEngine::setTrailVisible(bool visible) {
    m_trailVisible = visible;
    auto& trail = GestureTrailOverlay::instance();
    trail.setDrawTrailLine(visible);
    if (!visible && !m_showActionHint.load()) {
        trail.hide();
        trail.releaseD2DResources();
    }
    LOG_INFO("手势轨迹显示状态: visible={}", visible);
}

void GestureEngine::setTrailFadeEnabled(bool enabled) {
    m_trailFadeEnabled = enabled;
    GestureTrailOverlay::instance().setFadeEnabled(enabled);
    LOG_INFO("Gesture trail fade-out animation updated: enabled={}", enabled);
}

void GestureEngine::setShowActionHint(bool show) {
    m_showActionHint = show;
    auto& trail = GestureTrailOverlay::instance();
    trail.setShowActionHint(show);
    if (!show && !m_trailVisible.load()) {
        trail.hide();
        trail.releaseD2DResources();
    }
    LOG_INFO("Gesture action hint text updated: show={}", show);
}

void GestureEngine::setAutoBypassFullscreen(bool enable) {
    m_autoBypassFullscreen = enable;
    if (!enable) {
        MouseHook::instance().setRecentBypassedGameWindow(nullptr);
    }
    if (!enable && tools3000::core::MouseHook::instance().isFullscreenSuspended()) {
        tools3000::core::MouseHook::instance().setFullscreenSuspended(false);
    }
    refreshForegroundBypass();
    LOG_INFO("手势全屏自动免打扰状态: enable={}", enable);
}

void GestureEngine::setLoopVirtualDesktop(bool enable) {
    m_loopVirtualDesktop.store(enable, std::memory_order_release);
    tools3000::core::VirtualDesktopController::instance().setLoopEnabled(enable);
    LOG_INFO("Gesture virtual desktop wrap-around loop updated: enable={}", enable);
}

void GestureEngine::setAutoBypassProRightClickApps(bool enable) {
    m_autoBypassProRightClickApps.store(enable, std::memory_order_release);
    refreshForegroundBypass();
    LOG_INFO("Gesture professional right-click app auto-bypass updated: enable={}", enable);
}

void GestureEngine::setTargetMode(const std::string& mode) {
    m_targetMode.store(parseGestureTargetMode(mode), std::memory_order_release);
    refreshForegroundBypass();
    LOG_INFO("手势目标窗口模式: {}", targetMode());
}

std::string GestureEngine::targetMode() const {
    return gestureTargetModeKey(m_targetMode.load(std::memory_order_acquire));
}

void GestureEngine::setInitialTimeoutMs(int ms) {
    const int clamped = (ms <= 0) ? 0 : std::clamp(ms, 100, 3000);
    m_initialTimeoutMs.store(clamped);
    LOG_INFO("手势起始超时已设置: initialTimeoutMs={}ms", clamped);
}

void GestureEngine::setPauseCancelEnabled(bool enabled) {
    m_pauseCancelEnabled.store(enabled, std::memory_order_release);
    LOG_INFO("Gesture pause-to-cancel updated: enabled={}", enabled);
}

void GestureEngine::setPauseCancelMs(int ms) {
    const int clamped = clampPauseCancelMs(ms);
    m_pauseCancelMs.store(clamped, std::memory_order_release);
    LOG_INFO("Gesture pause-to-cancel timeout updated: pauseCancelMs={}ms", clamped);
}

void GestureEngine::setMinSegmentDistance(int px) {
    const int clamped = std::clamp(px, 5, 100);
    m_minSegmentDistance.store(clamped, std::memory_order_release);
    {
        std::lock_guard lock(m_mutex);
        auto cfg = m_recognizer.config();
        cfg.minSegmentDistance = clamped;
        m_recognizer.setConfig(cfg);
    }
    syncRockerHookState();
    LOG_INFO("手势最小识别距离已设置: minSegmentDistance={}px", clamped);
}

void GestureEngine::setShapeMatchThreshold(int percent) {
    const int clamped = std::clamp(percent, 50, 100);
    m_shapeMatchThreshold.store(clamped, std::memory_order_release);
    LOG_INFO("Gesture shape match threshold updated: shapeMatchThreshold={}%", clamped);
}

void GestureEngine::setEnableRockerGestures(bool enable) {
    m_enableRockerGestures.store(enable, std::memory_order_release);
    if (!enable) {
        std::lock_guard lock(m_mutex);
        clearRockerAndSuffixSessionLocked();
    }
    syncRockerHookState();
    if (m_running.load(std::memory_order_acquire)) {
        refreshForegroundBypass();
    }
    LOG_INFO("Gesture rocker gestures updated: enable={}", enable);
}

void GestureEngine::setBypassModifier(const std::string& mod) {
    const GestureBypassModifier parsed = parseGestureBypassModifier(mod);
    m_bypassModifier.store(parsed, std::memory_order_release);
    MouseHook::instance().setBypassModifierCode(static_cast<uint8_t>(parsed));
    LOG_INFO("Gesture bypass modifier updated: mod={}", gestureBypassModifierToString(parsed));
}

std::string GestureEngine::bypassModifier() const {
    return gestureBypassModifierToString(m_bypassModifier.load(std::memory_order_acquire));
}

void GestureEngine::setHudPosition(const std::string& position) {
    const GestureHudPosition parsed = parseGestureHudPosition(position);
    m_hudPosition.store(parsed, std::memory_order_release);
    GestureTrailOverlay::instance().setHudPosition(parsed);
    LOG_INFO("Gesture HUD position updated: hudPosition={}", gestureHudPositionToString(parsed));
}

std::string GestureEngine::hudPosition() const {
    return gestureHudPositionToString(m_hudPosition.load(std::memory_order_acquire));
}

void GestureEngine::setCloseTabFallbackPolicy(const std::string& policy) {
    const CloseTabFallbackPolicy parsed = parseCloseTabFallbackPolicy(policy);
    m_closeTabFallbackPolicy.store(parsed, std::memory_order_release);
    tools3000::core::BuiltinCommandBus::instance().setCloseTabFallbackPolicy(parsed);
    LOG_INFO("Gesture close-tab fallback policy updated: policy={}", closeTabFallbackPolicyToString(parsed));
}

std::string GestureEngine::closeTabFallbackPolicy() const {
    return closeTabFallbackPolicyToString(m_closeTabFallbackPolicy.load(std::memory_order_acquire));
}

bool GestureEngine::pauseForMinutes(int minutes) {
    if (minutes <= 0) {
        m_timedPauseUntilMs.store(0, std::memory_order_release);
        if (m_paused.load(std::memory_order_acquire)) {
            return setPaused(false);
        }
        return true;
    }
    const int clampedMinutes = std::clamp(minutes, 1, 180);
    const int64_t nowMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now().time_since_epoch()).count();
    const int64_t untilMs = nowMs + static_cast<int64_t>(clampedMinutes) * 60LL * 1000LL;
    m_timedPauseUntilMs.store(untilMs, std::memory_order_release);
    const bool ok = setPaused(true);
    if (!ok) {
        m_timedPauseUntilMs.store(0, std::memory_order_release);
        return false;
    }
    m_watchdogCv.notify_all();
    LOG_INFO("Gesture engine timed pause enabled: minutes={}", clampedMinutes);
    return true;
}

int GestureEngine::pauseRemainingSec() const {
    const int64_t untilMs = m_timedPauseUntilMs.load(std::memory_order_acquire);
    if (untilMs <= 0 || !m_paused.load(std::memory_order_acquire)) {
        return 0;
    }
    const int64_t nowMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now().time_since_epoch()).count();
    const int64_t remMs = untilMs - nowMs;
    if (remMs <= 0) {
        return 0;
    }
    return static_cast<int>((remMs + 999) / 1000);
}

bool GestureEngine::checkTimedPauseExpiry() {
    const int64_t untilMs = m_timedPauseUntilMs.load(std::memory_order_acquire);
    if (untilMs <= 0) {
        return false;
    }
    const int64_t nowMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now().time_since_epoch()).count();
    if (nowMs < untilMs) {
        return false;
    }
    int64_t expected = untilMs;
    if (!m_timedPauseUntilMs.compare_exchange_strong(expected, 0, std::memory_order_acq_rel)) {
        return false;
    }
    if (m_paused.load(std::memory_order_acquire)) {
        LOG_INFO("Gesture engine timed pause expired; automatically resuming");
        (void)setPaused(false);
    }
    return true;
}

void GestureEngine::setTimedPauseUntilForTesting(int64_t steadyEpochMs) noexcept {
    m_timedPauseUntilMs.store(steadyEpochMs, std::memory_order_release);
}

void GestureEngine::setIgnoreNext(bool ignore) {
    MouseHook::instance().setIgnoreNext(ignore);
    LOG_INFO("Gesture ignore-next state updated: ignoreNext={}", ignore);
}

bool GestureEngine::isIgnoreNext() const {
    return MouseHook::instance().isIgnoreNext();
}

void GestureEngine::syncRockerHookState(const std::optional<GestureProfile>& resolvedProfile,
                                        bool blockedByBypass) {
    const bool enabled = m_enableRockerGestures.load(std::memory_order_acquire);
    const int dragThresholdPx = m_minSegmentDistance.load(std::memory_order_relaxed);
    if (!enabled || blockedByBypass) {
        MouseHook::instance().setRockerConfig(enabled && !blockedByBypass, false, false, dragThresholdPx, false);
        return;
    }
    const auto fallback = getProfile("default");
    const auto& effective = resolvedProfile ? resolvedProfile : fallback;
    const bool underPointerMode =
        (m_targetMode.load(std::memory_order_acquire) == GestureTargetMode::UnderPointer);

    auto resolveRockerBound = [&](const char* code) -> bool {
        const auto mapping = lookupProfileMapping(effective, fallback, code);
        if (mapping.has_value()) {
            // 当前生效作用域显式配置了 ActionType::None 时直接屏蔽该摇杆
            return mapping->enabled && mapping->action.type != ActionType::None;
        }
        if (!underPointerMode) {
            return false;
        }
        // UnderPointer 模式下光标可直接悬停于非前台专属应用窗口：
        // 只要任一 Profile 启用了该摇杆规则且当前作用域未显式屏蔽，底层钩子即开放至引擎按目标窗精判
        std::shared_lock lock(m_profileMutex);
        for (const auto& [_, prof] : m_profiles) {
            if (isActiveRockerMapping(prof.findMapping(code))) {
                return true;
            }
        }
        return false;
    };

    const bool rlBound = resolveRockerBound(kRockerCodeRightLeft);
    const bool lrBound = resolveRockerBound(kRockerCodeLeftRight);
    const bool rmBound = resolveRockerBound(kRockerCodeRightMiddle);
    const bool lmBound = resolveRockerBound(kRockerCodeLeftMiddle);
    MouseHook::instance().setRockerConfig(true, rlBound, lrBound, dragThresholdPx, rmBound, lmBound);
}

nlohmann::json GestureEngine::buildProfileExportPackage(
    const std::vector<GestureProfile>& profiles,
    const std::vector<ScopeRule>& scopeRules) {
    const auto now = std::chrono::system_clock::now();
    const std::time_t nowTime = std::chrono::system_clock::to_time_t(now);
    std::tm utcTm{};
    gmtime_s(&utcTm, &nowTime);
    std::ostringstream oss;
    oss << std::put_time(&utcTm, "%Y-%m-%dT%H:%M:%SZ");

    nlohmann::json profilesArr = nlohmann::json::array();
    for (const auto& prof : profiles) {
        profilesArr.push_back(prof.toJson());
    }
    nlohmann::json rulesArr = nlohmann::json::array();
    for (const auto& rule : scopeRules) {
        rulesArr.push_back(rule.toJson());
    }
    return {
        {"schemaVersion", 1},
        {"exportedAt", oss.str()},
        {"profiles", std::move(profilesArr)},
        {"scopeRules", std::move(rulesArr)}
    };
}

bool GestureEngine::validateProfileImportPackage(
    const nlohmann::json& pkg,
    std::vector<GestureProfile>& outProfiles,
    std::vector<ScopeRule>& outScopeRules,
    std::string& outError) {
    outProfiles.clear();
    outScopeRules.clear();
    outError.clear();

    if (!pkg.is_object()) {
        outError = "invalid package: root must be a JSON object";
        return false;
    }
    if (pkg.contains("schemaVersion")) {
        if (!pkg["schemaVersion"].is_number_integer()) {
            outError = "invalid schemaVersion: must be integer";
            return false;
        }
        const int ver = pkg["schemaVersion"].get<int>();
        if (ver < 1 || ver > 1) {
            outError = "unsupported schemaVersion";
            return false;
        }
    }
    if (!pkg.contains("profiles") || !pkg["profiles"].is_array() || pkg["profiles"].empty()) {
        outError = "invalid package: missing or empty profiles array";
        return false;
    }
    const auto& profArr = pkg["profiles"];
    if (profArr.size() > 256u) {
        outError = "invalid package: too many profiles";
        return false;
    }

    for (const auto& pj : profArr) {
        if (!pj.is_object() ||
            !pj.contains("name") || !pj["name"].is_string() ||
            pj["name"].get<std::string>().empty() ||
            !pj.contains("mappings") || !pj["mappings"].is_array()) {
            outError = "invalid profile entry in package";
            return false;
        }
        if (pj["mappings"].size() > 2048u) {
            outError = "invalid package: too many mappings in profile";
            return false;
        }
        for (const auto& mj : pj["mappings"]) {
            if (!mj.is_object() ||
                !mj.contains("gestureCode") || !mj["gestureCode"].is_string() ||
                mj["gestureCode"].get<std::string>().empty() ||
                !mj.contains("action") || !mj["action"].is_object()) {
                outError = "invalid mapping entry in package";
                return false;
            }
            const GestureAction parsedAct = GestureAction::fromJson(mj["action"]);
            if (!parsedAct.isValid()) {
                outError = "invalid gesture action payload in package";
                return false;
            }
        }
        outProfiles.push_back(GestureProfile::fromJson(pj));
    }

    if (pkg.contains("scopeRules")) {
        if (!pkg["scopeRules"].is_array() || pkg["scopeRules"].size() > 1024u) {
            outError = "invalid scopeRules array in package";
            return false;
        }
        for (const auto& rj : pkg["scopeRules"]) {
            if (!rj.is_object()) {
                outError = "invalid scopeRule entry in package";
                return false;
            }
            outScopeRules.push_back(ScopeRule::fromJson(rj));
        }
    }

    return true;
}

nlohmann::json GestureEngine::exportProfilePackageJson(const std::string& profileId) const {
    const std::string targetId = (profileId == "global") ? std::string("default") : profileId;
    if (targetId.empty() || targetId == "all" || targetId == "*") {
        return buildProfileExportPackage(getProfiles(), m_scopeRules.getRules());
    }
    const auto prof = getProfile(targetId);
    if (!prof.has_value()) {
        return nlohmann::json{};
    }
    std::vector<ScopeRule> relatedRules;
    for (const auto& rule : m_scopeRules.getRules()) {
        if (rule.effect == RuleEffect::UseProfile && rule.profileName == targetId) {
            relatedRules.push_back(rule);
        }
    }
    return buildProfileExportPackage({*prof}, relatedRules);
}

GestureEngine::ProfilePackageImportResult GestureEngine::importProfilePackageJson(
    const nlohmann::json& pkg,
    std::string_view mode,
    bool persist) {
    ProfilePackageImportResult result;
    if (mode != "merge" && mode != "replace") {
        result.error = "invalid import mode: expected merge or replace";
        return result;
    }

    std::vector<GestureProfile> incomingProfiles;
    std::vector<ScopeRule> incomingRules;
    if (!validateProfileImportPackage(pkg, incomingProfiles, incomingRules, result.error)) {
        return result;
    }

    std::unordered_map<std::string, GestureProfile> prevProfiles;
    {
        std::shared_lock lock(m_profileMutex);
        prevProfiles = m_profiles;
    }
    const auto prevRules = m_scopeRules.getRules();
    const bool prevEnableRocker = m_enableRockerGestures.load(std::memory_order_acquire);

    int totalMappings = 0;
    for (const auto& p : incomingProfiles) {
        totalMappings += static_cast<int>(p.getMappings().size());
    }

    bool shouldAutoEnableRocker = false;
    {
        std::unique_lock lock(m_profileMutex);
        if (mode == "replace") {
            m_profiles.clear();
            for (const auto& incoming : incomingProfiles) {
                m_profiles.insert_or_assign(incoming.name(), incoming);
            }
        } else {
            for (const auto& incoming : incomingProfiles) {
                auto it = m_profiles.find(incoming.name());
                if (it == m_profiles.end()) {
                    m_profiles.insert_or_assign(incoming.name(), incoming);
                } else {
                    for (const auto& mapping : incoming.getMappings()) {
                        it->second.addMapping(mapping);
                    }
                    for (const auto& [trigKey, trigState] : incoming.getAllTriggerStates()) {
                        if (trigState != TriggerModeState::Default) {
                            it->second.setTriggerState(trigKey, trigState);
                        }
                    }
                }
            }
        }
        if (!prevEnableRocker) {
            for (const auto& incoming : incomingProfiles) {
                auto curIt = m_profiles.find(incoming.name());
                if (curIt == m_profiles.end()) {
                    continue;
                }
                auto prevIt = prevProfiles.find(incoming.name());
                const std::optional<GestureProfile> prevOpt =
                    (prevIt != prevProfiles.end()) ? std::optional<GestureProfile>(prevIt->second) : std::nullopt;
                if (hasNewlyActivatedRockerRule(prevOpt, curIt->second)) {
                    shouldAutoEnableRocker = true;
                    break;
                }
            }
        }
    }

    if (shouldAutoEnableRocker && !m_enableRockerGestures.load(std::memory_order_acquire)) {
        m_enableRockerGestures.store(true, std::memory_order_release);
        LOG_INFO("Gesture rocker auto-enabled after importing profile package with active rocker rule");
    }

    if (pkg.contains("scopeRules") && pkg["scopeRules"].is_array()) {
        if (mode == "replace") {
            m_scopeRules.clearRules();
            m_scopeRules.addRules(incomingRules);
        } else if (!incomingRules.empty()) {
            std::vector<ScopeRule> mergedRules = prevRules;
            for (const auto& incRule : incomingRules) {
                auto it = std::find_if(mergedRules.begin(), mergedRules.end(), [&](const ScopeRule& r) {
                    return !incRule.id.empty() && r.id == incRule.id;
                });
                if (it != mergedRules.end()) {
                    *it = incRule;
                } else {
                    mergedRules.push_back(incRule);
                }
            }
            m_scopeRules.clearRules();
            m_scopeRules.addRules(mergedRules);
        }
    }

    syncBrowserFallbackRuleState();
    syncTriggerMask();
    refreshForegroundBypass();

    if (persist && !saveToConfig()) {
        {
            std::unique_lock lock(m_profileMutex);
            m_profiles = std::move(prevProfiles);
        }
        m_enableRockerGestures.store(prevEnableRocker, std::memory_order_release);
        m_scopeRules.clearRules();
        m_scopeRules.addRules(prevRules);
        syncBrowserFallbackRuleState();
        syncTriggerMask();
        refreshForegroundBypass();
        result.error = "failed to persist imported gesture profiles";
        return result;
    }

    result.success = true;
    result.importedProfiles = static_cast<int>(incomingProfiles.size());
    result.importedMappings = totalMappings;
    return result;
}

GestureEngine::TestRecognizeResult GestureEngine::testRecognizeCode(
    const std::string& code,
    const std::string& profileId) const {
    TestRecognizeResult res;
    if (code.empty()) return res;
    const std::string resolvedProfileId =
        (profileId.empty() || profileId == "global") ? std::string("default") : profileId;
    const auto active = getProfile(resolvedProfileId);
    const auto fallback = getProfile("default");
    const auto eff = resolveEffectiveMapping(active, fallback, code);
    if (!eff.mapping) return res;

    res.profileName = eff.sourceProfileName;
    res.actionName = gestureActionDisplayName(eff.mapping->action);
    res.actionType = static_cast<int>(eff.mapping->action.type);
    if (eff.isDisabled()) {
        res.matched = false;
        res.isDisabled = true;
    } else if (eff.mapping->action.type == ActionType::None) {
        res.matched = true;
        res.isDisabled = true;
    } else {
        res.matched = true;
        res.isDisabled = false;
    }
    return res;
}

std::vector<CustomGestureShape> GestureEngine::getCustomShapes() const {
    std::shared_lock lock(m_profileMutex);
    return m_customShapes;
}

std::optional<CustomGestureShape> GestureEngine::saveCustomShape(
    const std::string& name,
    const std::vector<ShapeSamplePoint>& rawPoints,
    const std::string& idOverride,
    bool persist) {
    auto norm32 = normalizeRawPointsTo32Vector(rawPoints);
    if (norm32.size() != kGestureShapeSampleCount) return std::nullopt;

    std::string trimmedName = name;
    while (!trimmedName.empty() && std::isspace(static_cast<unsigned char>(trimmedName.front()))) trimmedName.erase(trimmedName.begin());
    while (!trimmedName.empty() && std::isspace(static_cast<unsigned char>(trimmedName.back()))) trimmedName.pop_back();
    if (trimmedName.empty()) return std::nullopt;
    if (trimmedName.size() > 64) trimmedName.resize(64);

    const auto nowMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::system_clock::now().time_since_epoch()).count();
    std::string id = sanitizeCustomShapeId(idOverride);
    if (id.empty()) {
        id = "custom_" + std::to_string(nowMs);
    }

    CustomGestureShape shape{id, trimmedName, std::move(norm32), nowMs};
    std::vector<CustomGestureShape> previous;
    {
        std::unique_lock lock(m_profileMutex);
        previous = m_customShapes;
        auto it = std::find_if(m_customShapes.begin(), m_customShapes.end(),
                               [&](const CustomGestureShape& item) { return item.id == shape.id; });
        if (it != m_customShapes.end()) {
            *it = shape;
        } else {
            if (m_customShapes.size() >= kMaxCustomGestureShapes) return std::nullopt;
            m_customShapes.push_back(shape);
        }
    }
    if (persist && !saveToConfig()) {
        std::unique_lock lock(m_profileMutex);
        m_customShapes = std::move(previous);
        return std::nullopt;
    }
    LOG_INFO("Saved custom gesture shape: id={}, name={}", shape.id, shape.name);
    return shape;
}

bool GestureEngine::deleteCustomShape(const std::string& shapeId, bool persist) {
    const std::string normId = sanitizeCustomShapeId(shapeId);
    if (normId.empty()) return false;
    std::vector<CustomGestureShape> previous;
    bool removed = false;
    {
        std::unique_lock lock(m_profileMutex);
        previous = m_customShapes;
        const auto oldSize = m_customShapes.size();
        std::erase_if(m_customShapes, [&](const CustomGestureShape& item) { return item.id == normId; });
        removed = (m_customShapes.size() != oldSize);
    }
    if (!removed) return false;
    if (persist && !saveToConfig()) {
        std::unique_lock lock(m_profileMutex);
        m_customShapes = std::move(previous);
        return false;
    }
    LOG_INFO("Deleted custom gesture shape: id={}", normId);
    return true;
}

void GestureEngine::setProfile(const std::string& name, const GestureProfile& profile) {
    std::optional<GestureProfile> previousProfile;
    {
        std::unique_lock lock(m_profileMutex);
        if (auto it = m_profiles.find(name); it != m_profiles.end()) {
            previousProfile = it->second;
        }
        m_profiles.insert_or_assign(name, profile);
    }
    if (!m_enableRockerGestures.load(std::memory_order_acquire) &&
        hasNewlyActivatedRockerRule(previousProfile, profile)) {
        m_enableRockerGestures.store(true, std::memory_order_release);
        LOG_INFO("Gesture rocker auto-enabled after adding/enabling rocker rule in profile={}", name);
    }
    syncBrowserFallbackRuleState();
    syncTriggerMask();
    m_scopeRules.invalidateCaches();
    refreshForegroundBypass();
    LOG_INFO("设置手势配置集: name={}, 手势数={}", name, profile.getMappings().size());
}

std::optional<GestureProfile> GestureEngine::getProfile(const std::string& name) const {
    std::shared_lock lock(m_profileMutex);
    auto it = m_profiles.find(name);
    return it != m_profiles.end() ? std::optional<GestureProfile>(it->second) : std::nullopt;
}

std::vector<GestureProfile> GestureEngine::getProfiles() const {
    std::vector<GestureProfile> profiles;
    {
        std::shared_lock lock(m_profileMutex);
        profiles.reserve(m_profiles.size());
        for (const auto& [name, profile] : m_profiles) profiles.push_back(profile);
    }
    std::sort(profiles.begin(), profiles.end(), [](const auto& left, const auto& right) {
        return left.name() < right.name();
    });
    return profiles;
}

bool GestureEngine::removeProfile(const std::string& name) {
    bool removed = false;
    {
        std::unique_lock lock(m_profileMutex);
        removed = m_profiles.erase(name) > 0;
    }
    if (removed) {
        syncBrowserFallbackRuleState();
        syncTriggerMask();
        m_scopeRules.invalidateCaches();
        refreshForegroundBypass();
    }
    return removed;
}

void GestureEngine::setRecognizerConfig(const RecognizerConfig& config) {
    const RecognizerConfig sanitized = sanitizeRecognizerConfig(config);
    {
        std::lock_guard lock(m_mutex);
        m_recognizer.setConfig(sanitized);
    }
    const int clampedMinSeg = std::clamp(sanitized.minSegmentDistance, 5, 100);
    m_minSegmentDistance.store(clampedMinSeg, std::memory_order_release);
    MouseHook::instance().setRockerDragThreshold(clampedMinSeg);
}

RecognizerConfig GestureEngine::recognizerConfig() const {
    std::lock_guard lock(m_mutex);
    return m_recognizer.config();
}

void GestureEngine::setTrailCallback(TrailRenderCallback callback) {
    std::lock_guard lock(m_callbackMutex);
    m_trailCallback = std::move(callback);
}

// ── 鼠标事件处理管道 ─────────────────────────────────────────────────────────

bool GestureEngine::onMouseEvent(const MouseEvent& event) {
    std::function<void()> deferredCallback;
    bool intercepted = false;
    try {
        checkTimedPauseExpiry();
        std::unique_lock<std::mutex> lock(m_mutex);

        const bool screenRecording = m_screenRecordActive.load(std::memory_order_acquire);
        const bool suppressRelease = m_screenRecordSuppressRelease;

        if (!screenRecording && !suppressRelease) {
            if (!m_enabled.load(std::memory_order_acquire) ||
                m_paused.load(std::memory_order_acquire) ||
                m_recordingMode.load(std::memory_order_acquire)) {
                if (event.type == MouseEventType::RightUp && m_leftRockerSwallowRightUp) {
                    m_leftRockerSwallowRightUp = false;
                    return true;
                }
                if (event.type == MouseEventType::MiddleUp && m_leftRockerSwallowMiddleUp) {
                    m_leftRockerSwallowMiddleUp = false;
                    return true;
                }
                if (event.type == MouseEventType::LeftUp && m_rightRockerSwallowLeftUp) {
                    m_rightRockerSwallowLeftUp = false;
                    return true;
                }
                if (event.type == MouseEventType::MiddleUp && m_rightRockerSwallowMiddleUp) {
                    m_rightRockerSwallowMiddleUp = false;
                    return true;
                }
                if (consumeSuffixSwallowUpLocked(event.type)) {
                    return true;
                }
                if (event.type == MouseEventType::RightDown || event.type == MouseEventType::MiddleDown) {
                    LOG_INFO("手势引擎处于暂停或录制模式，放行所有按键");
                }
                return false;
            }
        }

        // 屏幕录制按住鼠标键+滚轮 或 双键摇杆捕获完成后的松手抑制期：
        // 吞掉紧随其后的配对按键抬起，彻底杜绝弹出右键菜单或泄漏孤立 UP
        if (!screenRecording && suppressRelease) {
            if (event.type == MouseEventType::LeftUp && m_rightRockerSwallowLeftUp) {
                // RButton+LClick 录制完成：吞掉配对 LeftUp，继续等待 RightUp 吞掉右键菜单
                m_rightRockerSwallowLeftUp = false;
                return true;
            }
            if (event.type == MouseEventType::MiddleUp && m_rightRockerSwallowMiddleUp) {
                // RButton+MClick 录制完成：吞掉配对 MiddleUp，继续等待 RightUp 吞掉右键菜单
                m_rightRockerSwallowMiddleUp = false;
                return true;
            }
            if (event.type != m_activeTriggerUp && consumeSuffixSwallowUpLocked(event.type)) {
                // 轨迹末端修饰键录制完成：吞掉配对按键抬起，继续等待主触发键抬起吞掉右键菜单
                return true;
            }
            if ((event.type == MouseEventType::RightUp && m_leftRockerSwallowRightUp) ||
                (event.type == MouseEventType::MiddleUp && m_leftRockerSwallowMiddleUp)) {
                // LButton+RClick / LButton+MClick 录制完成：吞掉配对右键/中键抬起并结束抑制期（绝不阻断左键抬起）
                if (event.type == MouseEventType::RightUp) m_leftRockerSwallowRightUp = false;
                else m_leftRockerSwallowMiddleUp = false;
                m_activeTriggerDown = MouseEventType::Move;
                m_activeTriggerUp = MouseEventType::Move;
                m_activeDownWasSuppressed = false;
                m_screenRecordSuppressRelease = false;
                m_screenRecordSuppressReleaseActive.store(false, std::memory_order_release);
                restoreStateAfterScreenRecordLocked();
                return true;
            }
            if (event.type == MouseEventType::LeftUp && (m_leftRockerSwallowRightUp || m_leftRockerSwallowMiddleUp)) {
                // 左键起手摇杆录制后用户先松开左键：清理左键按住态并透传 LeftUp，继续等待配对副键抬起
                m_leftHoldActive = false;
                m_leftHoldMovedTooFar = false;
                return false;
            }
            if (event.type == m_activeTriggerUp) {
                MouseHook::instance().resetTriggerState(/*preserveHeldAuxiliarySwallow=*/true);
                m_recognizer.reset();
                clearTrackingSessionFieldsLocked();
                m_state = GestureState::Idle;
                m_screenRecordSuppressRelease = false;
                m_screenRecordSuppressReleaseActive.store(false, std::memory_order_release);
                restoreStateAfterScreenRecordLocked();
                return true;
            }
            if (event.type == MouseEventType::WheelUp || event.type == MouseEventType::WheelDown) {
                return true;
            }
            if (event.type == MouseEventType::Move) {
                return false;
            }
            if (cancelsGestureTracking(event.type, m_activeTriggerDown)) {
                MouseHook::instance().resetTriggerState();
                m_recognizer.reset();
                clearTrackingSessionFieldsLocked();
                m_state = GestureState::Idle;
                clearRockerAndSuffixSessionLocked();
                m_screenRecordSuppressRelease = false;
                m_screenRecordSuppressReleaseActive.store(false, std::memory_order_release);
                restoreStateAfterScreenRecordLocked();
                return false;
            }
            return false;
        }

        // 全屏屏幕直接绘制手势录制拦截分支（100% 复用真实识别管线，绝不执行动作）
        if (screenRecording) {
            switch (m_state.load()) {
                case GestureState::Idle:
                    // 维护左键按住状态与 < 6px 防误伤位移护栏（支持屏幕录制态实时录得 LButton+RClick）
                    if (event.type == MouseEventType::Move) {
                        if (m_leftHoldActive && !m_leftHoldMovedTooFar &&
                            !isWithinRockerLeftMoveLimit(m_leftHoldStartPt, event.position)) {
                            m_leftHoldMovedTooFar = true;
                        }
                        break;
                    }
                    if (event.type == MouseEventType::LeftUp) {
                        m_leftHoldActive = false;
                        m_leftHoldMovedTooFar = false;
                        break;
                    }
                    if (event.type == MouseEventType::RightUp && m_leftRockerSwallowRightUp) {
                        m_leftRockerSwallowRightUp = false;
                        intercepted = true;
                        break;
                    }
                    if (event.type == MouseEventType::MiddleUp && m_leftRockerSwallowMiddleUp) {
                        m_leftRockerSwallowMiddleUp = false;
                        intercepted = true;
                        break;
                    }
                    if (consumeSuffixSwallowUpLocked(event.type)) {
                        intercepted = true;
                        break;
                    }

                    // 屏幕录制左键起手摇杆 (LButton+RClick / LButton+MClick)：按住左键且位移 < 6px 时按下右键或中键
                    if (shouldClearStaleLeftHold(m_leftHoldActive, event.hasLeftHoldTruth, event.leftHoldTruth)) {
                        m_leftHoldActive = false;
                        m_leftHoldMovedTooFar = false;
                    }
                    if ((event.type == MouseEventType::RightDown || event.type == MouseEventType::MiddleDown) && m_leftHoldActive) {
                        const bool isMiddle = (event.type == MouseEventType::MiddleDown);
                        const bool withinLimit =
                            !m_leftHoldMovedTooFar &&
                            isWithinRockerLeftMoveLimit(m_leftHoldStartPt, event.position);
                        const bool btnAllowed = isMiddle
                            ? ((m_screenRecordOptions.allowedTriggerMask & (GestureTriggerMask::Right | GestureTriggerMask::Middle)) != 0)
                            : ((m_screenRecordOptions.allowedTriggerMask & GestureTriggerMask::Right) != 0);
                        if (withinLimit && btnAllowed) {
                            m_gestureTraceId = tools3000::core::TraceId::begin();
                            const auto captured = buildScreenRecordResult(
                                ScreenEdgeZone::None, 0, MouseEventType::LeftDown,
                                isMiddle ? kRockerCodeLeftMiddle : kRockerCodeLeftRight);
                            (isMiddle ? m_leftRockerSwallowMiddleUp : m_leftRockerSwallowRightUp) = true;
                            const bool keepSuppress = event.downWasSuppressed;
                            if (keepSuppress) {
                                m_activeTriggerDown = event.type;
                                m_activeTriggerUp = isMiddle ? MouseEventType::MiddleUp : MouseEventType::RightUp;
                                m_activeDownWasSuppressed = true;
                            }
                            completeScreenRecordLocked(captured, keepSuppress, deferredCallback);
                            intercepted = true;
                        }
                        break;
                    }

                    if (isScreenRecordTriggerDown(event, m_screenRecordOptions.allowedTriggerMask)) {
                        m_gestureTraceId = tools3000::core::TraceId::begin();
                        m_screenRecordLastActivityTime = std::chrono::steady_clock::now();
                        beginTracking(event);
                        intercepted = true;
                    } else if (event.type == MouseEventType::LeftDown) {
                        // 普通左键按下（非边缘、非修饰）：100% 透传（保障正常点击“取消”与界面交互），
                        // 同时记录摇杆起点，若按住不移动 (< 6px) 且按下右键即可实时录得 LButton+RClick
                        m_rightRockerSwallowLeftUp = false;
                        m_leftHoldActive = true;
                        m_leftHoldMovedTooFar = false;
                        m_leftHoldStartPt = event.position;
                        m_leftHoldStartWindow = event.foregroundWindow;
                        m_leftHoldPrevFg = event.foregroundWindow;
                        m_screenRecordLastActivityTime = std::chrono::steady_clock::now();
                        intercepted = false;
                    } else if ((event.type == MouseEventType::WheelUp || event.type == MouseEventType::WheelDown) &&
                               event.edgeZone != ScreenEdgeZone::None) {
                        const uint32_t edgeWheelBit = edgeWheelMaskForZone(event.edgeZone);
                        if (edgeWheelBit != GestureTriggerMask::None &&
                            (m_screenRecordOptions.allowedTriggerMask & edgeWheelBit) != 0) {
                            m_gestureTraceId = tools3000::core::TraceId::begin();
                            const auto captured = buildScreenRecordResult(
                                event.edgeZone, event.modifiers, MouseEventType::Move, wheelBareCode(event.type));
                            completeScreenRecordLocked(captured, false, deferredCallback);
                            intercepted = true;
                        }
                    }
                    break;

                case GestureState::Tracking: {
                    const auto trackingDuration = std::chrono::duration_cast<std::chrono::seconds>(
                        std::chrono::steady_clock::now() - m_trackingStartTime).count();
                    if (trackingDuration > 15) {
                        LOG_WARN("手势追踪超过 15 秒超时未完成，自动重置状态机: elapsed={}s", trackingDuration);
                        cancelScreenRecordStrokeLocked();
                        intercepted = false;
                        break;
                    }
                    auto finishScreenRecordCapture = [&](const ScreenRecordResult& captured) {
                        const bool keepSuppress = m_activeDownWasSuppressed;
                        if (!keepSuppress) {
                            MouseHook::instance().resetTriggerState();
                            m_recognizer.reset();
                            clearTrackingSessionFieldsLocked();
                            m_state = GestureState::Idle;
                        }
                        completeScreenRecordLocked(captured, keepSuppress, deferredCallback);
                        intercepted = true;
                    };
                    if (event.type == MouseEventType::Move) {
                        updateScreenRecordTrackingLocked(event);
                        intercepted = false;
                    } else if (event.type == m_activeTriggerUp) {
                        endScreenRecordTrackingLocked(event, deferredCallback);
                        intercepted = true;
                    } else if (event.type != m_activeTriggerUp && consumeSuffixSwallowUpLocked(event.type)) {
                        intercepted = true;
                    } else if (isMouseButtonDownEvent(event.type) && event.type != m_activeTriggerDown) {
                        const bool movedBeyond = m_hasMovedBeyondThreshold ||
                            hasMovedBeyondDistance(m_gestureStartPt, event.position, m_recognizer.scaledMinSegmentDistancePx());
                        if (movedBeyond) {
                            if (!m_recognizer.points().empty()) {
                                const auto& lastPt = m_recognizer.points().back();
                                if (lastPt.x != event.position.x || lastPt.y != event.position.y) {
                                    m_recognizer.addPoint(event.position.x, event.position.y);
                                }
                            }
                            const std::string curDir = m_recognizer.currentEvaluation().code;
                            const char* suffixCode = strokeSuffixCodeForEvent(event.type);
                            if (!curDir.empty() && !m_recognizer.isScribbleCanceled() && suffixCode[0] != '\0') {
                                const auto captured = buildScreenRecordResult(
                                    m_gestureEdgeZone, m_gestureModifiers, m_activeTriggerDown, curDir + "+" + suffixCode);
                                m_suffixExecutedDuringTracking = true;
                                m_gestureConsumed = true;
                                setSuffixSwallowUpLocked(event.type);
                                finishScreenRecordCapture(captured);
                            } else {
                                cancelScreenRecordStrokeLocked();
                                intercepted = false;
                            }
                        } else if ((event.type == MouseEventType::LeftDown || event.type == MouseEventType::MiddleDown) &&
                                   m_activeTriggerDown == MouseEventType::RightDown && !m_wheelExecutedDuringTracking) {
                            const bool isMiddleRocker = (event.type == MouseEventType::MiddleDown);
                            const auto captured = buildScreenRecordResult(
                                ScreenEdgeZone::None, 0, MouseEventType::RightDown,
                                isMiddleRocker ? kRockerCodeRightMiddle : kRockerCodeRightLeft);
                            m_rockerExecutedDuringTracking = true;
                            m_gestureConsumed = true;
                            (isMiddleRocker ? m_rightRockerSwallowMiddleUp : m_rightRockerSwallowLeftUp) = true;
                            finishScreenRecordCapture(captured);
                        } else {
                            cancelScreenRecordStrokeLocked();
                            intercepted = false;
                        }
                    } else if (cancelsGestureTracking(event.type, m_activeTriggerDown)) {
                        cancelScreenRecordStrokeLocked();
                        intercepted = false;
                    } else if (isWheelEvent(event.type) && m_screenRecordOptions.allowButtonWheel) {
                        const bool movedBeyond = m_hasMovedBeyondThreshold ||
                            hasMovedBeyondDistance(m_gestureStartPt, event.position, m_recognizer.scaledMinSegmentDistancePx());
                        const std::string curDir = (movedBeyond && !m_recognizer.isScribbleCanceled())
                            ? m_recognizer.currentEvaluation().code : std::string{};
                        if (!curDir.empty()) {
                            const auto captured = buildScreenRecordResult(
                                m_gestureEdgeZone, m_gestureModifiers, m_activeTriggerDown, curDir + "+" + wheelBareCode(event.type));
                            m_suffixExecutedDuringTracking = true;
                            m_gestureConsumed = true;
                            finishScreenRecordCapture(captured);
                        } else if (m_activeTriggerDown != MouseEventType::LeftDown) {
                            const auto captured = buildScreenRecordResult(
                                m_gestureEdgeZone, m_gestureModifiers, m_activeTriggerDown, wheelBareCode(event.type));
                            m_wheelExecutedDuringTracking = true;
                            m_gestureConsumed = true;
                            finishScreenRecordCapture(captured);
                        }
                    }
                    break;
                }

                case GestureState::Executing:
                    break;
            }
            lock.unlock();
            if (deferredCallback) {
                deferredCallback();
            }
            return intercepted;
        }

        switch (m_state.load()) {
            case GestureState::Idle: {
                // 配对摇杆抬起消费（防止松手泄漏菜单或孤立 UP）
                if (event.type == MouseEventType::RightUp && m_leftRockerSwallowRightUp) {
                    m_leftRockerSwallowRightUp = false;
                    return true;
                }
                if (event.type == MouseEventType::MiddleUp && m_leftRockerSwallowMiddleUp) {
                    m_leftRockerSwallowMiddleUp = false;
                    return true;
                }
                if (event.type == MouseEventType::LeftUp && m_rightRockerSwallowLeftUp) {
                    m_rightRockerSwallowLeftUp = false;
                    return true;
                }
                if (event.type == MouseEventType::MiddleUp && m_rightRockerSwallowMiddleUp) {
                    m_rightRockerSwallowMiddleUp = false;
                    return true;
                }
                if (consumeSuffixSwallowUpLocked(event.type)) {
                    return true;
                }

                // 维护左键按住状态与 < 6px 防误伤位移护栏（用于 LButton+RClick 摇杆）
                if (event.type == MouseEventType::Move) {
                    if (m_leftHoldActive && !m_leftHoldMovedTooFar &&
                        !isWithinRockerLeftMoveLimit(m_leftHoldStartPt, event.position)) {
                        m_leftHoldMovedTooFar = true;
                    }
                    if (m_leftDoubleClickArmed.load(std::memory_order_relaxed)) observeEmptySpaceDoubleClickIdleEvent(event, deferredCallback);
                    return false;
                }
                if (event.type == MouseEventType::LeftUp) {
                    m_leftHoldActive = false;
                    m_leftHoldMovedTooFar = false;
                    if (m_leftDoubleClickArmed.load(std::memory_order_relaxed)) observeEmptySpaceDoubleClickIdleEvent(event, deferredCallback);
                    return false;
                }

                // 按住修饰键临时放行 (bypassModifier)：最高优先级直通原生行为，优先于修饰键手势前缀与摇杆
                const GestureBypassModifier bypassMod = m_bypassModifier.load(std::memory_order_acquire);
                if (bypassMod != GestureBypassModifier::None &&
                    isBypassModifierActiveInMask(bypassMod, event.modifiers)) {
                    if (event.type == MouseEventType::LeftDown) {
                        m_leftHoldActive = false;
                        m_leftHoldMovedTooFar = false;
                    }
                    if (m_leftDoubleClickArmed.load(std::memory_order_relaxed)) resetEmptySpaceDoubleClickState();
                    return false;
                }

                // #332 权威左键快照自愈：若底层钩子已确认左键未按住，立即清除过期左键锚点态
                if (shouldClearStaleLeftHold(m_leftHoldActive, event.hasLeftHoldTruth, event.leftHoldTruth)) {
                    m_leftHoldActive = false;
                    m_leftHoldMovedTooFar = false;
                }

                // 摇杆路径 B/D (LButton+RClick / LButton+MClick)：按住左键且位移 < 6px 时按下右键或中键
                if ((event.type == MouseEventType::RightDown || event.type == MouseEventType::MiddleDown) &&
                    m_leftHoldActive &&
                    m_enableRockerGestures.load(std::memory_order_acquire)) {
                    const bool isMiddle = (event.type == MouseEventType::MiddleDown);
                    const bool rockerConsumed = handleLeftHoldRockerDownLocked(
                        event,
                        isMiddle ? kRockerCodeLeftMiddle : kRockerCodeLeftRight,
                        isMiddle ? m_leftRockerSwallowMiddleUp : m_leftRockerSwallowRightUp);
                    if (shouldReinjectSuppressedRockerMiss(event.downWasSuppressed, rockerConsumed)) {
                        MouseHook::instance().clearSwallowUpForTrigger(event.type);
                        reinjectTriggerClick(event.type, true);
                    }
                    if (m_leftDoubleClickArmed.load(std::memory_order_relaxed)) resetEmptySpaceDoubleClickState();
                    return rockerConsumed;
                }

                // 普通左键按下（未开启左键手势触发时）：记录摇杆锚点并 100% 透传左键
                if (event.type == MouseEventType::LeftDown &&
                    !isGestureTriggerDown(event.type, MouseHook::instance().triggerMode(),
                                          MouseHook::instance().activeTriggerMask(), event.edgeZone)) {
                    m_rightRockerSwallowLeftUp = false;
                    if (m_enableRockerGestures.load(std::memory_order_acquire)) {
                        m_leftHoldActive = true;
                        m_leftHoldMovedTooFar = false;
                        m_leftHoldStartPt = event.position;
                        m_leftHoldStartWindow = event.foregroundWindow;
                        m_leftHoldPrevFg = event.foregroundWindow;
                    }
                    if (m_leftDoubleClickArmed.load(std::memory_order_relaxed)) {
                        observeEmptySpaceDoubleClickIdleEvent(event, deferredCallback);
                        if (deferredCallback) { lock.unlock(); deferredCallback(); }
                    }
                    return false;
                }
                if (m_leftDoubleClickArmed.load(std::memory_order_relaxed)) resetEmptySpaceDoubleClickState();

                if (event.type == MouseEventType::RightDown) {
                    m_leftRockerSwallowRightUp = false;
                }
                if (event.type == MouseEventType::MiddleDown) {
                    m_rightRockerSwallowMiddleUp = false;
                    m_leftRockerSwallowMiddleUp = false;
                }

                if (isGestureTriggerDown(event.type, MouseHook::instance().triggerMode(),
                                         MouseHook::instance().activeTriggerMask(), event.edgeZone)) {
                    // 单次忽略：下一次触发键按下直接透传并自动复位
                    if (MouseHook::instance().consumeIgnoreNext()) {
                        return false;
                    }
                    // 每次触发键按下 = 一次新的用户操作, 开启全新 TraceId 贯穿整条链路
                    m_gestureTraceId = tools3000::core::TraceId::begin();

                    HWND hwnd = event.foregroundWindow;
                    LOG_TRACE("触发键按下: trigger={}, pos=({},{}), hwnd=0x{:X}",
                              triggerButton(), event.position.x, event.position.y,
                              reinterpret_cast<uintptr_t>(hwnd));

                    // 零延迟响应：不再在按下热路径进行同步全屏判定、黑名单查询和进程枚举，直接开始追踪
                    beginTracking(event);
                    return true;  // 拦截触发键按下, 进入手势追踪
                } else if ((event.type == MouseEventType::WheelUp || event.type == MouseEventType::WheelDown) &&
                           event.edgeZone != ScreenEdgeZone::None) {
                    if (MouseHook::instance().consumeIgnoreNext()) {
                        return false;
                    }
                    // 屏幕边缘独立滚轮手势 (如屏幕顶栏滚轮调节音量)
                    m_gestureTraceId = tools3000::core::TraceId::begin();
                    m_gestureModifiers = event.modifiers;
                    m_gestureEdgeZone = event.edgeZone;
                    m_activeTriggerDown = MouseEventType::Move;
                    m_gestureStartWindow = event.foregroundWindow;
                    m_previousForeground = event.foregroundWindow;
                    m_gestureStartPt = event.position;
                    return handleWheelGesture(event);
                }
                break;
            }

            case GestureState::Tracking: {
                const auto trackingDuration = std::chrono::duration_cast<std::chrono::seconds>(
                    std::chrono::steady_clock::now() - m_trackingStartTime).count();
                if (trackingDuration > 15) {
                    LOG_WARN("手势追踪超过 15 秒超时未完成，自动重置状态机: elapsed={}s", trackingDuration);
                    cancelTracking();
                    return false;
                }
                if (event.type == MouseEventType::Move) {
                    updateTracking(event);
                    // 不拦截移动: 否则会吞掉光标移动, 导致右键拖动手势时鼠标"卡死不动"。
                    // 触发键的按下已被吞掉, 底层应用只会收到无按键的 hover 移动, 无副作用。
                    return false;
                } else if (event.type == m_activeTriggerUp) {
                    endTracking(event);
                    return true; // 拦截触发按键的抬起事件
                } else if (event.type == MouseEventType::LeftUp && m_rightRockerSwallowLeftUp) {
                    // RButton+LClick 配对左键抬起：静默消费，保持右键 Tracking 等待松开右键吞掉右键菜单
                    m_rightRockerSwallowLeftUp = false;
                    return true;
                } else if (event.type == MouseEventType::MiddleUp && m_rightRockerSwallowMiddleUp) {
                    // RButton+MClick 配对中键抬起：静默消费，保持右键 Tracking 等待松开右键吞掉右键菜单（支持连点）
                    m_rightRockerSwallowMiddleUp = false;
                    return true;
                } else if (event.type != m_activeTriggerUp && consumeSuffixSwallowUpLocked(event.type)) {
                    // 轨迹末端修饰键配对抬起：静默消费，保持主触发键 Tracking 等待松手吞掉右键菜单
                    return true;
                } else if (isMouseButtonDownEvent(event.type) && event.type != m_activeTriggerDown) {
                    const bool movedBeyond = m_hasMovedBeyondThreshold ||
                        hasMovedBeyondDistance(m_gestureStartPt, event.position, m_recognizer.scaledMinSegmentDistancePx());
                    if (movedBeyond && !m_wheelExecutedDuringTracking && !m_instantExecutedDuringTracking &&
                        !m_pauseCanceledDuringTracking && !m_speechlessShownDuringTracking && !m_rockerExecutedDuringTracking) {
                        if (handleStrokeSuffixLocked(event)) return true;
                    } else if (!movedBeyond && (event.type == MouseEventType::LeftDown || event.type == MouseEventType::MiddleDown) &&
                               m_activeTriggerDown == MouseEventType::RightDown && m_enableRockerGestures.load(std::memory_order_acquire) &&
                               !m_wheelExecutedDuringTracking && !m_instantExecutedDuringTracking &&
                               !m_pauseCanceledDuringTracking && !m_suffixExecutedDuringTracking) {
                        const bool isMiddleRocker = (event.type == MouseEventType::MiddleDown);
                        return handleRightHoldRockerDownLocked(
                            event, isMiddleRocker ? kRockerCodeRightMiddle : kRockerCodeRightLeft,
                            isMiddleRocker ? m_rightRockerSwallowMiddleUp : m_rightRockerSwallowLeftUp);
                    }
                    cancelTracking();
                    return false;
                } else if (cancelsGestureTracking(event.type, m_activeTriggerDown)) {
                    cancelTracking();
                    return false;
                } else if (isWheelEvent(event.type)) {
                    if (m_instantExecutedDuringTracking || m_pauseCanceledDuringTracking ||
                        m_speechlessShownDuringTracking || m_rockerExecutedDuringTracking) {
                        return false;
                    }
                    if (m_suffixExecutedDuringTracking) return handleStrokeSuffixLocked(event);
                    const bool movedBeyond = m_hasMovedBeyondThreshold ||
                        hasMovedBeyondDistance(m_gestureStartPt, event.position, m_recognizer.scaledMinSegmentDistancePx());
                    if (movedBeyond) {
                        if (handleStrokeSuffixLocked(event)) return true;
                        if (!m_recognizer.currentEvaluation().code.empty() && !m_recognizer.isScribbleCanceled()) return false;
                    }
                    return handleWheelGesture(event);
                }
                return false;
            }

            case GestureState::Executing:
                // 动作执行中，忽略事件但不一定拦截，如果拦截可能会影响脚本的输入注入
                break;
        }
        return false;
    } catch (const std::exception& e) {
        LOG_ERROR("GestureEngine 发生未捕获异常: {}", e.what());
        return false;
    } catch (...) {
        LOG_ERROR("GestureEngine 发生未知异常");
        return false;
    }
}

void GestureEngine::ensureTrackingContextResolvedLocked() {
    if (m_contextResolved.load(std::memory_order_acquire)) return;
    if (m_contextWorker.joinable()) {
        std::unique_lock ctxLock(m_contextResultMutex);
        m_contextResultCv.wait_for(ctxLock, std::chrono::milliseconds(15), [&]() {
            return m_contextResolved.load(std::memory_order_acquire);
        });
    } else {
        const AsyncContextResult syncRes = resolveContextInternal(m_previousForeground, m_gestureStartPt);
        std::lock_guard ctxLock(m_contextResultMutex);
        m_latestContextResult = syncRes;
        m_contextResolved.store(true, std::memory_order_release);
    }
}

bool GestureEngine::handleRightHoldRockerDownLocked(
    const MouseEvent& event, const char* rockerCode, bool& swallowUpFlag) {
    if (hasMovedBeyondDistance(m_gestureStartPt, event.position, m_recognizer.scaledMinSegmentDistancePx())) {
        cancelTracking();
        return false;
    }
    ensureTrackingContextResolvedLocked();
    bool rockerContextDisabled = false;
    if (m_contextResolved.load(std::memory_order_acquire)) {
        AsyncContextResult res;
        { std::lock_guard ctxLock(m_contextResultMutex); res = m_latestContextResult; }
        if (res.disabled || isTriggerDisabledInProfile(res.profile, m_fallbackProfile, m_activeTriggerDown, m_gestureEdgeZone)) {
            rockerContextDisabled = true;
        } else {
            m_gestureStartWindow = res.targetWindow;
            m_activeProfile = res.profile;
            m_profileResolvedLocally = true;
        }
    }
    if (!rockerContextDisabled) {
        const auto profile = m_activeProfile ? m_activeProfile : resolveProfile(m_gestureStartWindow);
        const auto fallback = m_fallbackProfile ? m_fallbackProfile : getProfile("default");
        if (const auto mapping = lookupProfileMapping(profile, fallback, rockerCode);
            mapping && mapping->enabled && mapping->action.type != ActionType::None) {
            m_rockerExecutedDuringTracking = true;
            m_gestureConsumed = true;
            swallowUpFlag = true;
            tools3000::core::TraceId::setCurrent(m_gestureTraceId);
            LOG_INFO("Rocker gesture executed: code={}, action={}, profile={}",
                     rockerCode, mapping->action.name, profile ? profile->name() : "default");
            if (hasOverlayVisuals() && !mapping->silentToast && m_showActionHint.load(std::memory_order_acquire)) {
                auto& trail = GestureTrailOverlay::instance();
                if (!m_trailOverlayActivated) trail.beginTrail();
                trail.setRecognized(true);
                trail.endTrail(gestureActionDisplayName(mapping->action));
                m_trailOverlayActivated = false;
            }
            executeActionInternal(mapping->action, m_gestureStartWindow, m_previousForeground,
                                  m_gestureStartPt, event.position, false);
            return true;
        }
    }
    cancelTracking();
    return false;
}

bool GestureEngine::handleLeftHoldRockerDownLocked(
    const MouseEvent& event, const char* rockerCode, bool& swallowUpFlag) {
    if (!m_leftHoldMovedTooFar && isWithinRockerLeftMoveLimit(m_leftHoldStartPt, event.position)) {
        const HWND ctxFg = event.foregroundWindow ? event.foregroundWindow : m_leftHoldPrevFg;
        const AsyncContextResult ctx = resolveContextInternal(ctxFg, event.position);
        const auto defaultProf = getProfile("default");
        if (!ctx.disabled && ctx.profile.has_value() &&
            !isTriggerDisabledInProfile(ctx.profile, defaultProf, MouseEventType::RightDown, ScreenEdgeZone::None)) {
            if (const auto mapping = lookupProfileMapping(ctx.profile, defaultProf, rockerCode);
                mapping && mapping->enabled && mapping->action.type != ActionType::None) {
                if (MouseHook::instance().consumeIgnoreNext()) return false;
                m_gestureTraceId = tools3000::core::TraceId::begin();
                tools3000::core::TraceId::setCurrent(m_gestureTraceId);
                swallowUpFlag = true;
                LOG_INFO("Rocker gesture executed: code={}, action={}, profile={}",
                         rockerCode, mapping->action.name, ctx.profile->name());
                if (hasOverlayVisuals() && !mapping->silentToast && m_showActionHint.load(std::memory_order_acquire)) {
                    auto& trail = GestureTrailOverlay::instance();
                    trail.beginTrail();
                    trail.setRecognized(true);
                    trail.endTrail(gestureActionDisplayName(mapping->action));
                }
                executeActionInternal(mapping->action, ctx.targetWindow, ctxFg, m_leftHoldStartPt, event.position, false);
                return true;
            }
        }
    }
    return false;
}

void GestureEngine::setSuffixSwallowUpLocked(MouseEventType downType) noexcept {
    m_suffixSwallowUpMask |= suffixSwallowBitForDown(downType);
}

bool GestureEngine::consumeSuffixSwallowUpLocked(MouseEventType upType) noexcept {
    const uint8_t bit = suffixSwallowBitForUp(upType);
    if (bit == 0 || (m_suffixSwallowUpMask & bit) == 0) return false;
    m_suffixSwallowUpMask &= static_cast<uint8_t>(~bit);
    return true;
}

bool GestureEngine::handleStrokeSuffixLocked(const MouseEvent& event) {
    const char* suffixCode = strokeSuffixCodeForEvent(event.type);
    if (!suffixCode || suffixCode[0] == '\0' || event.type == m_activeTriggerDown || m_recognizer.isScribbleCanceled()) {
        return false;
    }
    if (!m_suffixExecutedDuringTracking && !m_recognizer.points().empty()) {
        const auto& lastPt = m_recognizer.points().back();
        if (lastPt.x != event.position.x || lastPt.y != event.position.y) {
            m_recognizer.addPoint(event.position.x, event.position.y);
        }
    }
    std::string curDir = m_recognizer.isScribbleCanceled() ? std::string{} : m_recognizer.currentEvaluation().code;
    if (curDir.empty()) return false;

    ensureTrackingContextResolvedLocked();
    const std::string requiredPrefix = formatFullGestureCode(m_gestureEdgeZone, m_gestureModifiers, m_activeTriggerDown, "");
    if (!m_profileResolvedLocally && m_contextResolved.load(std::memory_order_acquire)) {
        AsyncContextResult res;
        { std::lock_guard ctxLock(m_contextResultMutex); res = m_latestContextResult; }
        if (res.disabled || isTriggerDisabledInProfile(res.profile, m_fallbackProfile, m_activeTriggerDown, m_gestureEdgeZone)) {
            return false;
        }
        m_gestureStartWindow = res.targetWindow;
        m_activeProfile = res.profile;
        m_profileResolvedLocally = true;
        if (!m_suffixExecutedDuringTracking) {
            syncRecognizerHintsAndShapeCacheLocked(m_activeProfile, m_fallbackProfile, requiredPrefix);
            curDir = m_recognizer.currentEvaluation().code;
            if (curDir.empty() || m_recognizer.isScribbleCanceled()) return false;
        }
    }
    const auto profile = m_activeProfile ? m_activeProfile : resolveProfile(m_gestureStartWindow);
    const auto fallback = m_fallbackProfile ? m_fallbackProfile : getProfile("default");
    if (!profile || isTriggerDisabledInProfile(profile, fallback, m_activeTriggerDown, m_gestureEdgeZone)) return false;

    const std::string bareWithSuffix = curDir + "+" + suffixCode;
    const std::string fullCode = requiredPrefix + bareWithSuffix;
    const auto matchedMapping = lookupGestureMapping(
        profile, fallback, fullCode, bareWithSuffix, shouldAllowBareRightFallback(profile, fallback, requiredPrefix));
    if (!matchedMapping) return false;

    const GestureAction& action = matchedMapping->action;
    const std::string matchedCode = matchedMapping->gestureCode.empty() ? fullCode : matchedMapping->gestureCode;
    m_suffixExecutedDuringTracking = true;
    m_gestureConsumed = true;
    if (!isWheelEvent(event.type)) setSuffixSwallowUpLocked(event.type);
    tools3000::core::TraceId::setCurrent(m_gestureTraceId);

    if (action.type == ActionType::None) {
        LOG_INFO("Stroke suffix gesture matched disabled/no-op action; consumed silently: matchedCode={}, profile={}",
                 matchedCode, profile->name());
        if (m_trailOverlayActivated && hasOverlayVisuals()) {
            auto& trail = GestureTrailOverlay::instance();
            trail.setRecognized(false); trail.setLiveAction(""); trail.endTrail("");
            m_trailOverlayActivated = false;
        }
        return true;
    }
    if (isWheelEvent(event.type) && action.type == ActionType::BuiltinCommand &&
        (action.builtinCmd == BuiltinCommand::PrevVirtualDesktop ||
         action.builtinCmd == BuiltinCommand::NextVirtualDesktop ||
         action.builtinCmd == BuiltinCommand::SwitchDesktop)) {
        const auto now = std::chrono::steady_clock::now();
        const auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(now - m_lastDesktopSwitchTime).count();
        if (isDesktopSwitchThrottled(elapsed, 120)) {
            LOG_DEBUG("Stroke suffix wheel virtual desktop switch throttled (elapsed={}ms < 120ms)", elapsed);
            return true;
        }
        m_lastDesktopSwitchTime = now;
    }
    LOG_INFO("Stroke suffix gesture executed: fullCode={}, matchedCode={}, action={}, profile={}",
             fullCode, matchedCode, action.name, profile->name());

    const bool isLiveOsdCmd = action.type == ActionType::BuiltinCommand &&
        (action.builtinCmd == BuiltinCommand::BrightnessUp || action.builtinCmd == BuiltinCommand::BrightnessDown ||
         action.builtinCmd == BuiltinCommand::AppVolumeUp || action.builtinCmd == BuiltinCommand::AppVolumeDown ||
         action.builtinCmd == BuiltinCommand::AppVolumeMute || action.builtinCmd == BuiltinCommand::DisableGesturesForCurrentApp);
    const bool isScreenCaptureCmd = action.type == ActionType::BuiltinCommand &&
        isScreenCaptureBuiltinCommand(action.builtinCmd);
    if (hasOverlayVisuals()) {
        auto& trail = GestureTrailOverlay::instance();
        if (isScreenCaptureCmd) {
            trail.hideImmediateAndSync(80);
            m_trailOverlayActivated = false;
        } else if (matchedMapping->silentToast || isLiveOsdCmd) {
            if (m_trailOverlayActivated) { trail.setLiveAction(""); trail.endTrail(""); m_trailOverlayActivated = false; }
        } else if (m_showActionHint.load(std::memory_order_acquire)) {
            if (!m_trailOverlayActivated) trail.beginTrail();
            const std::string dispName = gestureActionDisplayName(action);
            trail.setRecognized(true); trail.setLiveAction(dispName); trail.endTrail(dispName);
            m_trailOverlayActivated = false;
        } else if (m_trailOverlayActivated) {
            trail.endTrail(""); m_trailOverlayActivated = false;
        }
    }
    std::optional<GestureSpatialContext> suffixSpatialCtx;
    const RECT suffixRawBounds = m_recognizer.rawScreenBounds();
    const RECT suffixBounds = (suffixRawBounds.right > suffixRawBounds.left &&
                               suffixRawBounds.bottom > suffixRawBounds.top)
        ? suffixRawBounds
        : computeTrackPointsScreenBounds(m_recognizer.points());
    if (suffixBounds.right > suffixBounds.left && suffixBounds.bottom > suffixBounds.top) {
        suffixSpatialCtx = GestureSpatialContext{suffixBounds, m_trackingDpiScale};
    }
    executeActionInternal(action, m_gestureStartWindow, m_previousForeground, m_gestureStartPt,
                          event.position, m_gestureEdgeZone != ScreenEdgeZone::None,
                          std::move(suffixSpatialCtx));
    return true;
}

GestureEngine::AsyncContextResult GestureEngine::resolveContextInternal(HWND initialFg, POINT startPt) {
    AsyncContextResult res;
    auto rootIfLive = [](HWND hwnd) -> HWND {
        if (!hwnd || !IsWindow(hwnd)) return nullptr;
        HWND root = GetAncestor(hwnd, GA_ROOT);
        return root ? root : hwnd;
    };
    auto skipPassThrough = [](HWND hwnd) -> HWND {
        if (!hwnd) return nullptr;
        wchar_t cls[256] = {};
        GetClassNameW(hwnd, cls, 256);
        return isGesturePassThroughClassName(cls) ? nullptr : hwnd;
    };

    const bool testingIsolation = m_suppressReinjectForTesting.load(std::memory_order_relaxed);
    if (!testingIsolation && isGestureExemptOverlayActiveAtPoint(startPt)) {
        res.disabled = true;
        return res;
    }

    HWND fg = skipPassThrough(rootIfLive(initialFg ? initialFg : (testingIsolation ? nullptr : GetForegroundWindow())));
    HWND under = skipPassThrough(rootIfLive(WindowFromPoint(startPt)));
    if (under && !IsWindowVisible(under)) under = nullptr;
    if (testingIsolation && under) {
        // 单元测试合成坐标隔离：严禁嗅探宿主机其他进程窗口（如桌面 Progman、任务栏或外部游戏/CAD/贴图窗），
        // 仅允许命中当前测试进程显式创建的可见测试窗口，彻底杜绝宿主机桌面状态导致单测偶发串味失败。
        DWORD underPid = 0;
        GetWindowThreadProcessId(under, &underPid);
        if (underPid != GetCurrentProcessId()) {
            under = nullptr;
        }
    }
    HWND target = under ? under : fg;
    res.targetWindow = target;

    if (target && isGestureExemptInteractiveClassName(tools3000::core::WinUtils::getWindowClassName(target))) {
        res.disabled = true;
        return res;
    }

    // 1. 全屏独占与远控/虚拟机会话放行检查（尊重用户显式配置的专属应用规则，且非全屏 VM 宿主机标题栏不误拦）
    if (m_autoBypassFullscreen.load() && target) {
        const bool isFullscreenSuspend = tools3000::core::WinUtils::shouldSuspendGesturesForWindow(target);
        bool isRemoteVmBlocked = false;
        if (!isFullscreenSuspend && !hasExplicitUserProfile(target) && isRemoteOrVmClientWindow(target)) {
            if (tools3000::core::WinUtils::isWindowFullscreen(target)) {
                isRemoteVmBlocked = true;
            } else {
                RECT clientRc{};
                if (GetClientRect(target, &clientRc) && clientRc.right > clientRc.left && clientRc.bottom > clientRc.top) {
                    POINT tl{clientRc.left, clientRc.top};
                    POINT br{clientRc.right, clientRc.bottom};
                    if (ClientToScreen(target, &tl) && ClientToScreen(target, &br)) {
                        isRemoteVmBlocked =
                            (startPt.x >= tl.x && startPt.x < br.x && startPt.y >= tl.y && startPt.y < br.y);
                    } else {
                        isRemoteVmBlocked = true;
                    }
                } else {
                    isRemoteVmBlocked = true;
                }
            }
        }
        if (isFullscreenSuspend || isRemoteVmBlocked) {
            // #337 延迟加载/小窗放大自愈与跨窗首击 0ms 直通：发现目标窗为游戏时立刻写入无锁游戏窗缓存，
            // 若该游戏恰为当前前台窗口，同步刷新钩子层 0ms 全局直通态，避免后续右键再经工作线程补发
            if (isFullscreenSuspend && !hasExplicitUserProfile(target) &&
                tools3000::core::WinUtils::classifyWindowScene(target) == tools3000::core::FullscreenScene::Game) {
                MouseHook::instance().setRecentBypassedGameWindow(target);
                if (target == fg) {
                    refreshForegroundBypass(target);
                }
            }
            res.disabled = true;
            return res;
        }
    }

    // 2. 黑名单例外规则检查
    if (matchesConfiguredExceptionRule(target)) {
        res.disabled = true;
        return res;
    }

    // 3. 解析作用域 Profile
    res.profile = resolveProfile(target);
    return res;
}

void GestureEngine::contextWorkerLoop(std::stop_token stopToken) {
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    while (!stopToken.stop_requested()) {
        ContextJob job;
        {
            std::unique_lock lock(m_contextMutex);
            m_contextCv.wait(lock, [&]() {
                return m_pendingContextJob.epoch > 0 || stopToken.stop_requested();
            });
            if (stopToken.stop_requested()) break;
            job = m_pendingContextJob;
            m_pendingContextJob.epoch = 0;
        }

        if (job.epoch != m_contextEpoch.load(std::memory_order_relaxed)) {
            continue;
        }

        AsyncContextResult res = resolveContextInternal(job.initialFg, job.startPt);

        {
            std::lock_guard lock(m_contextResultMutex);
            if (job.epoch == m_contextEpoch.load(std::memory_order_relaxed)) {
                m_latestContextResult = res;
                m_contextResolved.store(true, std::memory_order_release);
                m_contextResultCv.notify_all();
            }
        }
    }
}

bool GestureEngine::checkMissedPhysicalReleaseLocked(
    std::chrono::steady_clock::time_point now,
    bool isFromMoveEvent) {
    if (!MouseHook::instance().isInstalled() ||
        m_state.load(std::memory_order_relaxed) != GestureState::Tracking) {
        return false;
    }
    const int vk = physicalVkForTriggerDown(m_activeTriggerDown);
    if (vk == 0) {
        return false;
    }
    const bool asyncDown = (GetAsyncKeyState(vk) & 0x8000) != 0;
    if (asyncDown) {
        m_observedPhysicalTriggerDown = true;
        return false;
    }

    // 未吞没初始按下（如左键手势）或内核已将物理按下同步至异步按键表：asyncDown==0 直接证明物理已松手
    if (!m_activeDownWasSuppressed || m_observedPhysicalTriggerDown) {
        return true;
    }

    // WH_MOUSE_LL 吞没按下时，Windows 内核不更新 gafAsyncKeyState；
    // 检测光标或前台窗口是否进入过 UIPI 高权限窗口盲区（钩子在盲区内收不到 WM_RBUTTONUP）
    bool overHigherIntegrity = false;
    POINT curPt{};
    if (GetCursorPos(&curPt)) {
        if (HWND hover = WindowFromPoint(curPt)) {
            HWND hoverRoot = GetAncestor(hover, GA_ROOT);
            if (!hoverRoot) hoverRoot = hover;
            if (tools3000::core::WinUtils::isWindowHigherIntegrity(hoverRoot)) {
                overHigherIntegrity = true;
            }
        }
    }
    if (!overHigherIntegrity) {
        if (HWND fg = GetForegroundWindow()) {
            HWND fgRoot = GetAncestor(fg, GA_ROOT);
            if (!fgRoot) fgRoot = fg;
            if (tools3000::core::WinUtils::isWindowHigherIntegrity(fgRoot)) {
                overHigherIntegrity = true;
            }
        }
    }
    if (overHigherIntegrity) {
        m_enteredHigherIntegrityDuringTracking = true;
    }
    if (m_enteredHigherIntegrityDuringTracking) {
        const auto silentMs = std::chrono::duration_cast<std::chrono::milliseconds>(
            now - m_lastHookEventTime).count();
        if ((!isFromMoveEvent && silentMs >= 80) ||
            (isFromMoveEvent && !overHigherIntegrity && silentMs >= 60)) {
            return true;
        }
    }
    return false;
}

void GestureEngine::watchdogWorkerLoop(std::stop_token stopToken) {
    while (!stopToken.stop_requested()) {
        const bool fastTick =
            (m_state.load(std::memory_order_relaxed) == GestureState::Tracking) ||
            m_screenRecordActive.load(std::memory_order_acquire) ||
            m_screenRecordSuppressReleaseActive.load(std::memory_order_acquire);
        {
            std::unique_lock lock(m_watchdogMutex);
            m_watchdogCv.wait_for(
                lock,
                std::chrono::milliseconds(fastTick ? 40 : 80),
                [&]() { return stopToken.stop_requested(); });
        }
        if (stopToken.stop_requested()) break;

        // 定时暂停倒计时到期自动恢复检查
        checkTimedPauseExpiry();

        // 全屏屏幕录制看门狗：监测 Esc 取消边沿与 30 秒无操作防挂死安全超时
        if (m_screenRecordActive.load(std::memory_order_acquire)) {
            std::string cancelReason;
            {
                std::lock_guard lock(m_mutex);
                if (m_screenRecordActive.load(std::memory_order_relaxed)) {
                    const auto now = std::chrono::steady_clock::now();
                    if (m_screenRecordOptions.watchEscapeKey) {
                        const bool escDown = (GetAsyncKeyState(VK_ESCAPE) & 0x8000) != 0;
                        if (!escDown) {
                            m_screenRecordEscWasDownOnStart = false;
                        } else if (!m_screenRecordEscWasDownOnStart) {
                            cancelReason = "escape";
                        }
                    }
                    if (cancelReason.empty() && m_screenRecordOptions.timeoutMs > 0) {
                        const auto idleMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                            now - m_screenRecordLastActivityTime).count();
                        if (idleMs >= m_screenRecordOptions.timeoutMs) {
                            cancelReason = "timeout";
                        }
                    }
                }
            }
            if (!cancelReason.empty()) {
                cancelScreenRecord(cancelReason);
                continue;
            }
        }

        // 滚轮捕获完成后的松手抑制兜底清理（防丢失物理 Up 事件导致钩子长时间保持抑制）
        if (m_screenRecordSuppressReleaseActive.load(std::memory_order_acquire)) {
            std::lock_guard lock(m_mutex);
            if (m_screenRecordSuppressRelease) {
                const auto now = std::chrono::steady_clock::now();
                const auto suppressMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                    now - m_screenRecordSuppressSince).count();
                if (suppressMs >= 1500 || checkMissedPhysicalReleaseLocked(now, false)) {
                    LOG_DEBUG("Gesture screen-record release suppression watchdog cleanup after {}ms", suppressMs);
                    MouseHook::instance().resetTriggerState();
                    m_recognizer.reset();
                    clearTrackingSessionFieldsLocked();
                    m_state = GestureState::Idle;
                    clearRockerAndSuffixSessionLocked();
                    m_screenRecordSuppressRelease = false;
                    m_screenRecordSuppressReleaseActive.store(false, std::memory_order_release);
                    restoreStateAfterScreenRecordLocked();
                }
            }
            continue;
        }

        // 低频同步前台窗口全屏/禁用绕行原子标志（兜底窗口最大化切换全屏或 UIPI 漏发 WinEvent）
        if (m_enabled.load(std::memory_order_relaxed) &&
            !m_paused.load(std::memory_order_relaxed) &&
            !m_recordingMode.load(std::memory_order_relaxed) &&
            !m_screenRecordActive.load(std::memory_order_acquire) &&
            !m_screenRecordSuppressReleaseActive.load(std::memory_order_acquire) &&
            m_state.load(std::memory_order_relaxed) == GestureState::Idle) {
            HWND curFg = GetForegroundWindow();
            HWND curRoot = curFg ? GetAncestor(curFg, GA_ROOT) : nullptr;
            if (curFg && !curRoot) curRoot = curFg;
            RECT curRect{0, 0, 0, 0};
            if (curRoot) {
                GetWindowRect(curRoot, &curRect);
            }
            const size_t curTitleHash = (curRoot && m_scopeRules.hasTitleRules())
                ? std::hash<std::wstring>{}(tools3000::core::WinUtils::getWindowTitle(curRoot))
                : 0;
            bool needRefreshBypass = false;
            {
                std::lock_guard lock(m_bypassEvalMutex);
                if (curRoot != m_lastBypassEvalHwnd ||
                    curRect.left != m_lastBypassEvalRect.left ||
                    curRect.top != m_lastBypassEvalRect.top ||
                    curRect.right != m_lastBypassEvalRect.right ||
                    curRect.bottom != m_lastBypassEvalRect.bottom ||
                    curTitleHash != m_lastBypassEvalTitleHash) {
                    needRefreshBypass = true;
                }
            }
            if (needRefreshBypass) {
                refreshForegroundBypass(curRoot);
            }
        }

        if (m_state.load(std::memory_order_relaxed) == GestureState::Tracking) {
            std::lock_guard lock(m_mutex);
            if (m_state.load(std::memory_order_relaxed) == GestureState::Tracking) {
                const auto now = std::chrono::steady_clock::now();
                const bool inScreenRecord = m_screenRecordActive.load(std::memory_order_relaxed);
                if (checkMissedPhysicalReleaseLocked(now, false)) {
                    LOG_DEBUG("Gesture watchdog detected missed physical button release across UIPI boundary; canceling frozen gesture");
                    if (inScreenRecord) {
                        cancelScreenRecordStrokeLocked();
                    } else {
                        cancelTracking();
                    }
                    continue;
                }

                const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                    now - m_trackingStartTime).count();

                if (inScreenRecord) {
                    const auto idleSinceLastEventMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                        now - m_lastHookEventTime).count();
                    if (shouldWatchdogAbortGesture(elapsedMs, idleSinceLastEventMs)) {
                        LOG_WARN("手势看门狗触发超时强制熔断，自动重置状态机: elapsed={}ms", elapsedMs);
                        cancelScreenRecordStrokeLocked();
                    }
                    continue;
                }

                if (!m_instantExecutedDuringTracking && !m_wheelExecutedDuringTracking &&
                    !m_suffixExecutedDuringTracking &&
                    shouldTriggerInitialTimeout(
                        m_hasMovedBeyondThreshold,
                        !m_lastRecognizedDirections.empty(),
                        elapsedMs,
                        m_initialTimeoutMs.load(std::memory_order_relaxed))) {
                    const MouseEventType trigger = m_activeTriggerDown;
                    const bool downSuppressed = m_activeDownWasSuppressed;
                    const bool hwPressed = MouseHook::instance().isHardwareButtonPressed(trigger);
                    LOG_DEBUG("Gesture initial stationary timeout reached ({}ms), restoring native button down", elapsedMs);
                    cancelTracking();
                    reinjectTriggerDownOnly(trigger, downSuppressed, hwPressed);
                    continue;
                }

                // 划动中途停顿超时自动取消 (Pause-to-Cancel，零鼠标钩子热路径开销)
                const auto pausedElapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                    now - m_pauseAnchorTime).count();
                if (shouldTriggerPauseCancel(
                        m_pauseCancelEnabled.load(std::memory_order_relaxed),
                        m_hasMovedBeyondThreshold,
                        m_instantExecutedDuringTracking,
                        m_wheelExecutedDuringTracking || m_suffixExecutedDuringTracking,
                        m_pauseCanceledDuringTracking,
                        pausedElapsedMs,
                        m_pauseCancelMs.load(std::memory_order_relaxed))) {
                    m_pauseCanceledDuringTracking = true;
                    m_gestureConsumed = true;
                    LOG_INFO("Gesture pause-to-cancel triggered after {}ms hold", pausedElapsedMs);
                    if (m_trailOverlayActivated && hasOverlayVisuals()) {
                        auto& trail = GestureTrailOverlay::instance();
                        trail.setRecognized(false);
                        trail.setLiveAction("");
                        trail.endTrail("");
                        m_trailOverlayActivated = false;
                    }
                    continue;
                }

                // 连续乱画满 10 秒拟人「无语」彩蛋：即使停在原地未再抖动鼠标，看门狗也准时弹出红底白三点
                if (!m_speechlessShownDuringTracking &&
                    shouldTriggerGestureSpeechless(
                        m_hasMovedBeyondThreshold,
                        m_instantExecutedDuringTracking,
                        m_wheelExecutedDuringTracking || m_suffixExecutedDuringTracking,
                        m_pauseCanceledDuringTracking,
                        elapsedMs)) {
                    m_speechlessShownDuringTracking = true;
                    m_gestureConsumed = true;
                    if (hasOverlayVisuals()) {
                        if (!m_trailOverlayActivated) {
                            activateOverlayIfNeededLocked(true);
                        }
                        auto& trail = GestureTrailOverlay::instance();
                        trail.setRecognized(false);
                        trail.setLiveAction(kGestureSpeechlessMarker);
                    }
                    LOG_INFO("Gesture speechless easter egg triggered after {}ms continuous drawing", elapsedMs);
                }

                const auto idleSinceLastEventMs = std::chrono::duration_cast<std::chrono::milliseconds>(
                    now - m_lastHookEventTime).count();
                if (shouldWatchdogAbortGesture(elapsedMs, idleSinceLastEventMs)) {
                    LOG_WARN("手势看门狗触发超时强制熔断，自动重置状态机: elapsed={}ms", elapsedMs);
                    cancelTracking();
                }
            }
        }
    }
}

void GestureEngine::activateOverlayIfNeededLocked(bool includeRecognizerPoints) {
    const bool screenRecording = m_screenRecordActive.load(std::memory_order_acquire);
    if (m_trailOverlayActivated || (!screenRecording && !hasOverlayVisuals())) {
        return;
    }
    if (screenRecording && !GestureTrailOverlay::instance().isInitialized()) {
        return;
    }
    m_trailOverlayActivated = true;
    auto& trail = GestureTrailOverlay::instance();
    trail.beginTrail();
    if (screenRecording || m_trailVisible.load(std::memory_order_relaxed)) {
        if (includeRecognizerPoints && !m_recognizer.points().empty()) {
            for (const auto& pt : m_recognizer.points()) {
                trail.addPoint(static_cast<float>(pt.x), static_cast<float>(pt.y));
            }
        } else {
            for (const auto& pt : m_pendingTrailPoints) {
                trail.addPoint(static_cast<float>(pt.x), static_cast<float>(pt.y));
            }
        }
    }
    m_pendingTrailPoints.clear();
}

double GestureEngine::resolveTrackingDpiScaleLocked(POINT pt) const noexcept {
    const double testOverride = m_dpiScaleOverrideForTesting.load(std::memory_order_relaxed);
    if (std::isfinite(testOverride) && testOverride > 0.0) {
        return std::clamp(testOverride, 1.0, 4.0);
    }
    if (m_suppressReinjectForTesting.load(std::memory_order_relaxed)) {
        return 1.0;
    }
    return std::clamp(static_cast<double>(tools3000::core::dpi::scaleAtPoint(pt)), 1.0, 4.0);
}

bool GestureEngine::shouldAllowBareRightFallback(
    const std::optional<GestureProfile>& activeProfile,
    const std::optional<GestureProfile>& fallbackProfile,
    std::string_view requiredPrefix) const noexcept {
    const TriggerMode configured = m_configuredTriggerMode.load(std::memory_order_acquire);
    bool rightEnabled =
        (configured != TriggerMode::MiddleOnly &&
         configured != TriggerMode::X1Only &&
         configured != TriggerMode::X2Only);
    if (activeProfile) {
        const TriggerModeState st = activeProfile->getTriggerState("right");
        if (st == TriggerModeState::Enabled) rightEnabled = true;
        else if (st == TriggerModeState::Disabled) rightEnabled = false;
        else if (fallbackProfile) {
            const TriggerModeState defSt = fallbackProfile->getTriggerState("right");
            if (defSt == TriggerModeState::Enabled) rightEnabled = true;
            else if (defSt == TriggerModeState::Disabled) rightEnabled = false;
        }
    } else if (fallbackProfile) {
        const TriggerModeState defSt = fallbackProfile->getTriggerState("right");
        if (defSt == TriggerModeState::Enabled) rightEnabled = true;
        else if (defSt == TriggerModeState::Disabled) rightEnabled = false;
    }
    return allowsBareRightCodeFallback(requiredPrefix, configured, rightEnabled);
}

void GestureEngine::syncRecognizerHintsAndShapeCacheLocked(
    const std::optional<GestureProfile>& activeProfile,
    const std::optional<GestureProfile>& fallbackProfile,
    const std::string& requiredPrefix) {
    const bool allowBareFallback = shouldAllowBareRightFallback(activeProfile, fallbackProfile, requiredPrefix);
    const ProfileRecognitionHints hints =
        computeProfileRecognitionHints(activeProfile, fallbackProfile, requiredPrefix, allowBareFallback);
    m_recognizer.updateProfileHints(hints);

    const auto customShapesSnap = getCustomShapes();
    m_compiledShapePrefix = requiredPrefix;
    m_compiledPrimaryShapes = compileGestureShapeTemplates(
        collectShapeMatchCandidates(activeProfile, fallbackProfile, requiredPrefix));
    m_compiledPrimaryNamedShapes = collectAndCompileNamedShapeTemplates(
        activeProfile, fallbackProfile, requiredPrefix, customShapesSnap);
    m_compiledHasBareFallback = allowBareFallback;
    if (m_compiledHasBareFallback) {
        m_compiledBareShapes = compileGestureShapeTemplates(
            collectShapeMatchCandidates(activeProfile, fallbackProfile, ""));
        m_compiledBareNamedShapes = collectAndCompileNamedShapeTemplates(
            activeProfile, fallbackProfile, "", customShapesSnap);
    } else {
        m_compiledBareShapes.clear();
        m_compiledBareNamedShapes.clear();
    }
    m_compiledShapeReady = true;
}

void GestureEngine::beginTracking(const MouseEvent& event) {
    m_activeTriggerDown = event.type;
    m_activeTriggerUp = triggerUpFor(event.type);
    m_activeDownWasSuppressed = (event.type != MouseEventType::LeftDown) && event.downWasSuppressed;
    m_wheelExecutedDuringTracking = false;
    m_rockerExecutedDuringTracking = false;
    m_suffixExecutedDuringTracking = false;
    m_instantExecutedDuringTracking = false;
    m_pauseCanceledDuringTracking = false;
    m_speechlessShownDuringTracking = false;
    m_hasMovedBeyondThreshold = false;
    m_trailOverlayActivated = false;
    m_pendingTrailPoints.clear();
    m_gestureConsumed = false;
    m_enteredHigherIntegrityDuringTracking = false;
    const int trigVk = physicalVkForTriggerDown(event.type);
    m_observedPhysicalTriggerDown =
        (trigVk != 0 && MouseHook::instance().isInstalled() &&
         (GetAsyncKeyState(trigVk) & 0x8000) != 0);
    m_trackingStartTime = std::chrono::steady_clock::now();
    m_lastHookEventTime = m_trackingStartTime;
    m_pauseAnchorPt = { event.position.x, event.position.y };
    m_pauseAnchorTime = m_trackingStartTime;
    m_trackingStartEventTimestamp = event.timestamp.time_since_epoch().count() > 0
        ? event.timestamp
        : m_trackingStartTime;

    // 按触发光标所在显示器 DPI 自动归一化识别阈值与几何容差（4K/2K/混屏同手感）
    const bool screenRecording = m_screenRecordActive.load(std::memory_order_acquire);
    m_trackingDpiScale = resolveTrackingDpiScaleLocked(event.position);
    m_activeProfile.reset();
    const std::string requiredPrefix = formatFullGestureCode(
        event.edgeZone, event.modifiers, m_activeTriggerDown, "");
    if (screenRecording) {
        // 屏幕录制态：全开 8 方向均衡扇区（与设置页画板 100% 同源），确保斜向笔画可直接录入
        auto recCfg = m_recognizer.config();
        recCfg.minSegmentDistance = m_minSegmentDistance.load(std::memory_order_relaxed);
        recCfg.dpiScale = m_trackingDpiScale;
        recCfg.profileHints.activeDiagonalMask =
            ProfileRecognitionHints::kBitUR |
            ProfileRecognitionHints::kBitUL |
            ProfileRecognitionHints::kBitDL |
            ProfileRecognitionHints::kBitDR;
        m_recognizer.setConfig(recCfg);
        m_recognizer.reset();
        m_recognizer.addPoint(event.position.x, event.position.y);
    } else {
        m_fallbackProfile = getProfile("default");
        {
            const bool initialBareFallback = shouldAllowBareRightFallback(std::nullopt, m_fallbackProfile, requiredPrefix);
            auto recCfg = m_recognizer.config();
            recCfg.minSegmentDistance = m_minSegmentDistance.load(std::memory_order_relaxed);
            recCfg.dpiScale = m_trackingDpiScale;
            recCfg.profileHints = computeProfileRecognitionHints(
                std::nullopt, m_fallbackProfile, requiredPrefix, initialBareFallback);
            m_recognizer.setConfig(recCfg);
        }
        m_recognizer.reset();
        m_recognizer.addPoint(event.position.x, event.position.y);

        // 预编译默认 Profile 形状模板，待异步活跃 Profile 到达后自动热切换
        syncRecognizerHintsAndShapeCacheLocked(std::nullopt, m_fallbackProfile, requiredPrefix);
    }

    // 钩子里只做轻量命中：overlay 仍在 TOPMOST 时 WindowFromPoint 常打到覆盖层。
    // 真正的选窗放到松手后的输入线程（先把 overlay 沉底，再用 EnumWindows 穿透）。
    // 钩子回调里不走 EnumWindows（可能和目标线程互锁）。按下时只记下坐标与最近的外部窗口；
    // 松手后的输入线程会把 overlay 沉底再穿透选窗。
    m_gestureStartPt = { event.position.x, event.position.y };
    m_gestureEndPt = m_gestureStartPt;
    m_gestureModifiers = event.modifiers;  // 记录手势开始时的修饰键状态
    m_gestureEdgeZone = event.edgeZone;    // 记录手势开始时的屏幕边缘区域
    m_lastRecognizedDirections.clear();
    m_lastLiveCode.clear();
    m_liveHeldLabel.clear();
    m_liveHadMatch = false;
    m_liveMatchTick = 0;
    m_hasLiveEvalPt = false;
    m_lastLiveEvalPt = { 0, 0 };
    m_lastLiveEvalTime = m_trackingStartTime;
    m_cachedLiveEval = {};
    m_cachedScribbleCanceled = false;
    m_profileResolvedLocally = screenRecording;
    m_contextResolved.store(screenRecording, std::memory_order_release);

    HWND initialFg = event.foregroundWindow;
    m_previousForeground = initialFg;
    POINT startPt = m_gestureStartPt;

    // 异步解析窗口上下文 (Lazy Context Resolution)：
    // 屏幕录制态无视窗口黑名单与 Profile，跳过异步解析；正常态在 worker 线程执行。
    if (!screenRecording) {
        const uint64_t epoch = m_contextEpoch.fetch_add(1, std::memory_order_acq_rel) + 1;
        {
            std::lock_guard lock(m_contextMutex);
            m_pendingContextJob = {epoch, initialFg, startPt};
        }
        m_contextCv.notify_one();
    }

    m_state = GestureState::Tracking;
    MouseHook::instance().setIsTracking(true);

    // 延迟激活轨迹覆盖层：按下右键尚未移动超过 minSegmentDistance 前只暂存起点，
    // 彻底避免普通右键单击在光标处闪出起始光点。
    if ((screenRecording && GestureTrailOverlay::instance().isInitialized()) ||
        (hasOverlayVisuals() && m_trailVisible.load(std::memory_order_relaxed))) {
        m_pendingTrailPoints.push_back({event.position.x, event.position.y});
    }

    LOG_TRACE("手势追踪开始: pos=({},{}), modifiers=0x{:02X}, edgeZone={}, trailVisible={}",
              event.position.x, event.position.y, m_gestureModifiers, static_cast<int>(m_gestureEdgeZone), m_trailVisible.load());
}

void GestureEngine::updateTracking(const MouseEvent& event) {
    const auto now = std::chrono::steady_clock::now();
    if (checkMissedPhysicalReleaseLocked(now, true)) {
        LOG_DEBUG("Gesture move callback detected missed physical button release; canceling frozen gesture");
        cancelTracking();
        return;
    }
    m_lastHookEventTime = now;

    // 若本次追踪已通过 instantExecute / 摇杆 / 轨迹末端后缀执行完毕或已停顿取消，忽略松手前的所有后续移动
    if (m_instantExecutedDuringTracking || m_pauseCanceledDuringTracking ||
        m_rockerExecutedDuringTracking || m_suffixExecutedDuringTracking) {
        return;
    }

    // 无后台上下文线程时（如单元测试环境），同步解析窗口上下文
    if (!m_profileResolvedLocally && !m_contextResolved.load(std::memory_order_acquire) &&
        !m_contextWorker.joinable()) {
        const AsyncContextResult syncRes = resolveContextInternal(m_previousForeground, m_gestureStartPt);
        {
            std::lock_guard lock(m_contextResultMutex);
            m_latestContextResult = syncRes;
            m_contextResolved.store(true, std::memory_order_release);
        }
    }

    // 检查异步上下文解析是否就绪
    bool profileJustResolved = false;
    if (!m_profileResolvedLocally && m_contextResolved.load(std::memory_order_acquire)) {
        AsyncContextResult res;
        {
            std::lock_guard lock(m_contextResultMutex);
            res = m_latestContextResult;
        }
        if (res.disabled || isTriggerDisabledInProfile(res.profile, m_fallbackProfile, m_activeTriggerDown, m_gestureEdgeZone)) {
            LOG_INFO("手势异步检测命中黑名单或全屏独占，取消手势并补发原按键");
            const MouseEventType trigger = m_activeTriggerDown;
            const bool downSuppressed = m_activeDownWasSuppressed;
            const bool hwPressed = MouseHook::instance().isHardwareButtonPressed(trigger);
            cancelTracking();
            reinjectTriggerDownOnly(trigger, downSuppressed, hwPressed);
            return;
        }
        m_gestureStartWindow = res.targetWindow;
        m_activeProfile = res.profile;
        m_profileResolvedLocally = true;
        profileJustResolved = true;
        const std::string requiredPrefix = formatFullGestureCode(
            m_gestureEdgeZone, m_gestureModifiers, m_activeTriggerDown, "");
        syncRecognizerHintsAndShapeCacheLocked(m_activeProfile, m_fallbackProfile, requiredPrefix);
        m_lastLiveCode.clear(); // 强制触发实时动作识别重算，杜绝单笔画手势预览常驻灰色
    }

    const auto wallElapsed = std::chrono::duration_cast<std::chrono::milliseconds>(now - m_trackingStartTime).count();
    int64_t eventElapsed = 0;
    if (event.timestamp.time_since_epoch().count() > 0 &&
        event.timestamp >= m_trackingStartEventTimestamp) {
        eventElapsed = std::chrono::duration_cast<std::chrono::milliseconds>(
            event.timestamp - m_trackingStartEventTimestamp).count();
    }
    const int64_t elapsed = (std::max)(wallElapsed, eventElapsed);

    const int64_t startDx = static_cast<int64_t>(event.position.x) - static_cast<int64_t>(m_gestureStartPt.x);
    const int64_t startDy = static_cast<int64_t>(event.position.y) - static_cast<int64_t>(m_gestureStartPt.y);
    const int minSegDist = m_minSegmentDistance.load(std::memory_order_relaxed);
    const double scaledMinSegPx = m_recognizer.scaledMinSegmentDistancePx();
    const double startDistSq = static_cast<double>(startDx * startDx + startDy * startDy);
    const int pauseJitterRadiusSq = (std::max)(
        kPauseCancelJitterRadiusSq,
        static_cast<int>(std::lround(static_cast<double>(kPauseCancelJitterRadiusSq) *
                                     m_trackingDpiScale * m_trackingDpiScale)));
    const bool wasBeyondThreshold = m_hasMovedBeyondThreshold;
    if (!m_hasMovedBeyondThreshold &&
        (startDistSq >= scaledMinSegPx * scaledMinSegPx)) {
        m_hasMovedBeyondThreshold = true;
        // 首次跨过最小识别距离时重置停顿锚点与计时起点，避免把起笔前停留计入停顿取消时长
        m_pauseAnchorPt = { event.position.x, event.position.y };
        m_pauseAnchorTime = now;
    } else if (wasBeyondThreshold &&
               hasMovedBeyondPauseAnchor(event.position.x, event.position.y,
                                         m_pauseAnchorPt.x, m_pauseAnchorPt.y,
                                         pauseJitterRadiusSq)) {
        // 仅当光标移动超过 6dp 抗抖半径时刷新停顿锚点
        m_pauseAnchorPt = { event.position.x, event.position.y };
        m_pauseAnchorTime = now;
    }

    // B5.1: 起始静止超时检查（尚未跨过起始识别阈值进入正式划线追踪前，超过 initialTimeoutMs 自动退回原生右键）
    if (shouldTriggerInitialTimeout(
            m_hasMovedBeyondThreshold,
            !m_lastRecognizedDirections.empty(),
            elapsed,
            m_initialTimeoutMs.load(std::memory_order_relaxed))) {
        const MouseEventType trigger = m_activeTriggerDown;
        const bool downSuppressed = m_activeDownWasSuppressed;
        const bool hwPressed = MouseHook::instance().isHardwareButtonPressed(trigger);
        LOG_DEBUG("Gesture initial stationary timeout reached on move ({}ms), restoring native button down", elapsed);
        cancelTracking();
        reinjectTriggerDownOnly(trigger, downSuppressed, hwPressed);
        return;
    }

    // 仅启用屏幕边缘中键单击（未启用该边缘滑动）时：不激活轨迹线也不走滑动识别；
    // 若用户移动超过阈值，仅记录阈值已跨过并在松手时安全取消，绝不误触发单击。
    if (isEdgeMiddleClickOnlySession(m_activeProfile, m_fallbackProfile, m_activeTriggerDown, m_gestureEdgeZone)) {
        if (m_hasMovedBeyondThreshold) {
            m_gestureConsumed = true;
        }
        return;
    }

    m_recognizer.addPoint(event.position.x, event.position.y);

    TrailRenderCallback callback;
    {
        std::lock_guard lock(m_callbackMutex);
        callback = m_trailCallback;
    }

    const bool showTrailLine = m_trailVisible.load();
    const bool showOverlay = hasOverlayVisuals();
    const int64_t evalDx = static_cast<int64_t>(event.position.x) - static_cast<int64_t>(m_lastLiveEvalPt.x);
    const int64_t evalDy = static_cast<int64_t>(event.position.y) - static_cast<int64_t>(m_lastLiveEvalPt.y);
    const int64_t evalRadiusPx = (std::max<int64_t>)(6, static_cast<int64_t>(std::llround(6.0 * m_trackingDpiScale)));
    const int64_t evalRadiusSq = evalRadiusPx * evalRadiusPx;
    const auto evalElapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(now - m_lastLiveEvalTime).count();
    const bool needEval = !m_hasLiveEvalPt ||
                          profileJustResolved ||
                          (evalDx * evalDx + evalDy * evalDy >= evalRadiusSq) ||
                          (evalElapsedMs >= 25);

    if (needEval) {
        m_hasLiveEvalPt = true;
        m_lastLiveEvalPt = { event.position.x, event.position.y };
        m_lastLiveEvalTime = now;
        m_cachedLiveEval = m_recognizer.currentEvaluation();
        if (!m_cachedLiveEval.directions.empty() && !m_hasMovedBeyondThreshold) {
            m_hasMovedBeyondThreshold = true;
            m_pauseAnchorPt = { event.position.x, event.position.y };
            m_pauseAnchorTime = now;
        }
        m_cachedScribbleCanceled = m_hasMovedBeyondThreshold && m_recognizer.isScribbleCanceled();
        if (m_cachedScribbleCanceled) {
            m_gestureConsumed = true;
        }
    }
    const bool scribbleCanceledNow = m_cachedScribbleCanceled;
    const std::vector<Direction>& dirs = m_cachedLiveEval.directions;

    // 尚未跨过最小识别距离（且未满无语彩蛋阈值）前绝不唤醒轨迹覆盖层，只缓冲起笔与途经坐标
    if (!m_hasMovedBeyondThreshold && elapsed < kGestureSpeechlessThresholdMs) {
        if (showOverlay && showTrailLine && m_pendingTrailPoints.size() < 128) {
            if (m_pendingTrailPoints.empty()) {
                m_pendingTrailPoints.push_back({event.position.x, event.position.y});
            } else {
                const auto& prevPt = m_pendingTrailPoints.back();
                const int pdx = event.position.x - prevPt.x;
                const int pdy = event.position.y - prevPt.y;
                if (pdx * pdx + pdy * pdy >= 4) {
                    m_pendingTrailPoints.push_back({event.position.x, event.position.y});
                }
            }
        }
        if (callback) {
            callback({}, dirs);
        }
        return;
    }

    if (showOverlay && !m_trailOverlayActivated) {
        activateOverlayIfNeededLocked(false);
    }

    auto& trail = GestureTrailOverlay::instance();
    if (showTrailLine && m_trailOverlayActivated) {
        trail.addPoint(
            static_cast<float>(event.position.x),
            static_cast<float>(event.position.y)
        );
    }

    if (elapsed >= kGestureSpeechlessThresholdMs) {
        m_gestureConsumed = true;
        if (showOverlay && m_trailOverlayActivated && !m_speechlessShownDuringTracking) {
            // 连续画了 8 秒仍未松手：弹出红底 3 个大白点「无语」对话彩蛋，持续停留直到用户松手
            m_speechlessShownDuringTracking = true;
            trail.setRecognized(false);
            trail.setLiveAction(kGestureSpeechlessMarker);
            LOG_INFO("Gesture speechless easter egg triggered on move ({}ms)", elapsed);
        }
    } else if (scribbleCanceledNow) {
        // 实时同步乱晃/打圈/超限反悔状态：立即撤销先前动作胶囊并置灰轨迹，杜绝画成乱麻还挂着旧动作名称
        m_liveHadMatch = false;
        m_liveHeldLabel.clear();
        m_lastLiveCode.clear();
        if (showOverlay && m_trailOverlayActivated) {
            trail.setRecognized(false);
            trail.setLiveAction("");
        }
    } else {
        std::string bareCode = m_cachedLiveEval.code;
        const int shapeThreshold = m_shapeMatchThreshold.load(std::memory_order_relaxed);
        const bool hasNamedShapeTemplates = m_compiledShapeReady &&
            (!m_compiledPrimaryNamedShapes.empty() ||
             (m_compiledHasBareFallback && !m_compiledBareNamedShapes.empty()));
        const bool shouldReevaluateShape =
            needEval && (shapeThreshold < 100 || hasNamedShapeTemplates) && m_recognizer.points().size() >= 2;
        if (bareCode != m_lastLiveCode || shouldReevaluateShape || profileJustResolved) {
            const bool codeChanged = (bareCode != m_lastLiveCode);
            m_lastLiveCode = bareCode;
            if (codeChanged) {
                m_lastRecognizedDirections = dirs;
            }

            std::string liveLabel;
            ResolvedGestureMatch resolved;
            if (!dirs.empty() || ((shapeThreshold < 100 || hasNamedShapeTemplates) && m_recognizer.points().size() >= 2)) {
                const std::string requiredPrefix = formatFullGestureCode(
                    m_gestureEdgeZone, m_gestureModifiers, m_activeTriggerDown, "");
                const std::string fullCode = requiredPrefix + bareCode;
                const bool cacheAligned = (m_compiledShapeReady && m_compiledShapePrefix == requiredPrefix);
                const auto* primaryTemplates = cacheAligned ? &m_compiledPrimaryShapes : nullptr;
                const auto* bareTemplates = (cacheAligned && m_compiledHasBareFallback) ? &m_compiledBareShapes : nullptr;
                const auto* primaryNamed = cacheAligned ? &m_compiledPrimaryNamedShapes : nullptr;
                const auto* bareNamed = (cacheAligned && m_compiledHasBareFallback) ? &m_compiledBareNamedShapes : nullptr;
                const bool liveBareFallback = shouldAllowBareRightFallback(
                    m_activeProfile, m_fallbackProfile, requiredPrefix);
                resolved = resolveGestureMappingWithShapeFallback(
                    m_activeProfile, m_fallbackProfile,
                    fullCode, bareCode, requiredPrefix,
                    m_recognizer.points(), shapeThreshold, minSegDist,
                    &m_cachedLiveEval.simplifiedSegments,
                    m_trackingDpiScale,
                    primaryTemplates,
                    bareTemplates,
                    liveBareFallback,
                    primaryNamed,
                    bareNamed);

                // B5.3: 仅精确方向命中允许触发 instantExecute（禁止对形状模糊兜底、首段裁噪或 ActionType::None 中途抢跑执行）
                if (resolved.mapping && !resolved.isShapeFallback && !resolved.isLeadingInertiaTrim &&
                    resolved.mapping->instantExecute &&
                    resolved.mapping->action.type != ActionType::None &&
                    !m_profileResolvedLocally) {
                    if (m_contextWorker.joinable() && !m_contextResolved.load(std::memory_order_acquire)) {
                        std::unique_lock ctxLock(m_contextResultMutex);
                        m_contextResultCv.wait_for(ctxLock, std::chrono::milliseconds(15), [&]() {
                            return m_contextResolved.load(std::memory_order_acquire);
                        });
                    }
                    AsyncContextResult ctxRes;
                    if (m_contextResolved.load(std::memory_order_acquire)) {
                        std::lock_guard ctxLock(m_contextResultMutex);
                        ctxRes = m_latestContextResult;
                    } else {
                        ctxRes = resolveContextInternal(m_previousForeground, m_gestureStartPt);
                    }
                    if (ctxRes.disabled || isTriggerDisabledInProfile(ctxRes.profile, m_fallbackProfile, m_activeTriggerDown, m_gestureEdgeZone)) {
                        const MouseEventType trigger = m_activeTriggerDown;
                        const bool downSuppressed = m_activeDownWasSuppressed;
                        cancelTracking();
                        reinjectTriggerClick(trigger, downSuppressed);
                        return;
                    }
                    m_gestureStartWindow = ctxRes.targetWindow;
                    m_activeProfile = ctxRes.profile;
                    m_profileResolvedLocally = true;
                    if (!m_activeProfile) {
                        const MouseEventType trigger = m_activeTriggerDown;
                        const bool downSuppressed = m_activeDownWasSuppressed;
                        cancelTracking();
                        reinjectTriggerClick(trigger, downSuppressed);
                        return;
                    }
                    syncRecognizerHintsAndShapeCacheLocked(m_activeProfile, m_fallbackProfile, requiredPrefix);
                    m_cachedLiveEval = m_recognizer.currentEvaluation();
                    bareCode = m_cachedLiveEval.code;
                    m_lastLiveCode = bareCode;
                    m_lastRecognizedDirections = m_cachedLiveEval.directions;
                    const std::string refreshedFullCode = requiredPrefix + bareCode;
                    const bool refreshedBareFallback = shouldAllowBareRightFallback(
                        m_activeProfile, m_fallbackProfile, requiredPrefix);
                    resolved = resolveGestureMappingWithShapeFallback(
                        m_activeProfile, m_fallbackProfile,
                        refreshedFullCode, bareCode, requiredPrefix,
                        m_recognizer.points(), shapeThreshold, minSegDist,
                        &m_cachedLiveEval.simplifiedSegments,
                        m_trackingDpiScale,
                        &m_compiledPrimaryShapes,
                        m_compiledHasBareFallback ? &m_compiledBareShapes : nullptr,
                        refreshedBareFallback,
                        &m_compiledPrimaryNamedShapes,
                        m_compiledHasBareFallback ? &m_compiledBareNamedShapes : nullptr);
                }

                if (resolved.mapping) {
                    if (showOverlay && m_trailOverlayActivated) {
                        trail.setRecognized(true);
                    }
                    if (resolved.mapping->silentToast) {
                        m_liveHadMatch = false;
                        m_liveHeldLabel.clear();
                        liveLabel.clear();
                    } else {
                        const std::string previewLabel = gestureActionHudPreviewLabel(resolved.mapping->action);
                        m_liveHadMatch = true;
                        m_liveMatchTick = GetTickCount();
                        m_liveHeldLabel = previewLabel;
                        liveLabel = previewLabel;
                    }
                } else if (keepLiveGestureMatch(
                               false, m_liveHadMatch,
                               GetTickCount() - m_liveMatchTick,
                               kLiveGestureMatchHoldMs)) {
                    liveLabel = m_liveHeldLabel;
                } else {
                    m_liveHadMatch = false;
                    m_liveHeldLabel.clear();
                    if (showOverlay && m_trailOverlayActivated) trail.setRecognized(false);
                    liveLabel.clear();
                }
            } else if (keepLiveGestureMatch(
                           false, m_liveHadMatch,
                           GetTickCount() - m_liveMatchTick,
                           kLiveGestureMatchHoldMs)) {
                liveLabel = m_liveHeldLabel;
            } else {
                m_liveHadMatch = false;
                m_liveHeldLabel.clear();
                if (showOverlay && m_trailOverlayActivated) trail.setRecognized(false);
            }

            if (showOverlay && m_trailOverlayActivated) {
                trail.setLiveAction(liveLabel);
            }

            if (resolved.mapping && !resolved.isShapeFallback && !resolved.isLeadingInertiaTrim &&
                resolved.mapping->instantExecute &&
                resolved.mapping->action.type != ActionType::None &&
                !m_instantExecutedDuringTracking) {
                m_instantExecutedDuringTracking = true;
                m_gestureConsumed = true;
                tools3000::core::TraceId::setCurrent(m_gestureTraceId);
                LOG_INFO("Instant gesture executed during tracking: code={}, action={}",
                         bareCode, resolved.mapping->action.name);
                const bool isInstantScreenCaptureCmd =
                    resolved.mapping->action.type == ActionType::BuiltinCommand &&
                    isScreenCaptureBuiltinCommand(resolved.mapping->action.builtinCmd);
                if (showOverlay && m_trailOverlayActivated) {
                    if (isInstantScreenCaptureCmd) {
                        trail.hideImmediateAndSync(80);
                    } else if (resolved.mapping->silentToast) {
                        trail.setLiveAction("");
                        trail.endTrail("");
                    } else {
                        trail.endTrail(resolved.mapping->action.name);
                    }
                }
                const POINT endPt = { event.position.x, event.position.y };
                m_gestureEndPt = endPt;
                std::optional<GestureSpatialContext> instantSpatialCtx;
                const RECT instantRawBounds = m_recognizer.rawScreenBounds();
                const RECT instantBounds = (instantRawBounds.right > instantRawBounds.left &&
                                            instantRawBounds.bottom > instantRawBounds.top)
                    ? instantRawBounds
                    : computeTrackPointsScreenBounds(m_recognizer.points());
                if (instantBounds.right > instantBounds.left && instantBounds.bottom > instantBounds.top) {
                    instantSpatialCtx = GestureSpatialContext{instantBounds, m_trackingDpiScale};
                }
                executeActionInternal(
                    resolved.mapping->action,
                    m_gestureStartWindow,
                    m_previousForeground,
                    m_gestureStartPt,
                    endPt,
                    m_gestureEdgeZone != ScreenEdgeZone::None,
                    std::move(instantSpatialCtx));
                if (callback) {
                    callback({}, dirs);
                }
                return;
            }
        }
    }

    if (callback) {
        callback({}, dirs);
    }
}

void GestureEngine::endTracking(const MouseEvent& event) {
    MouseHook::instance().resetTriggerState(/*preserveHeldAuxiliarySwallow=*/true);

    const MouseEventType triggerSnap = m_activeTriggerDown;
    const bool downSuppressed = m_activeDownWasSuppressed;
    const bool overlayWasActivated = m_trailOverlayActivated;

    auto clearTrackingSessionFields = [this]() { clearTrackingSessionFieldsLocked(); };

    if (m_instantExecutedDuringTracking || m_pauseCanceledDuringTracking ||
        m_wheelExecutedDuringTracking || m_rockerExecutedDuringTracking || m_suffixExecutedDuringTracking) {
        const bool wasWheel = m_wheelExecutedDuringTracking;
        const bool wasOverlayClear = m_wheelExecutedDuringTracking || m_rockerExecutedDuringTracking || m_suffixExecutedDuringTracking;
        if (wasOverlayClear && overlayWasActivated && hasOverlayVisuals()) {
            GestureTrailOverlay::instance().hide();
        }
        clearTrackingSessionFields();
        m_state = GestureState::Idle;
        if (wasWheel) {
            LOG_INFO("手势追踪结束: 滚轮手势已执行，成功抑制右键上下文菜单");
        } else {
            LOG_DEBUG("Gesture tracking ended after in-flight gesture execution; release suppressed");
        }
        return;
    }

    ensureTrackingContextResolvedLocked();

    if (m_contextResolved.load(std::memory_order_acquire)) {
        AsyncContextResult res;
        {
            std::lock_guard lock(m_contextResultMutex);
            res = m_latestContextResult;
        }
        if (res.disabled || isTriggerDisabledInProfile(res.profile, m_fallbackProfile, triggerSnap, m_gestureEdgeZone)) {
            const bool wasConsumed = m_gestureConsumed;
            LOG_INFO("手势抬起检测到当前窗口在手势黑名单或全屏放行，还原为原生点击");
            clearTrackingSessionFields();
            m_state = GestureState::Idle;
            if (overlayWasActivated && hasOverlayVisuals()) GestureTrailOverlay::instance().hide();
            if (!wasConsumed && downSuppressed) {
                reinjectTriggerClick(triggerSnap, downSuppressed);
            }
            return;
        }
        m_gestureStartWindow = res.targetWindow;
        m_activeProfile = res.profile;
    }

    auto activeProfileSnapshot = m_activeProfile;
    HWND startWindow = m_gestureStartWindow;
    HWND previousForeground = m_previousForeground;
    const POINT startPt = m_gestureStartPt;
    const POINT endPt = { event.position.x, event.position.y };
    m_gestureEndPt = endPt;
    const uint8_t gestureModsSnap = m_gestureModifiers;
    const ScreenEdgeZone edgeZoneSnap = m_gestureEdgeZone;
    const bool movedBeyondThresholdSnap = m_hasMovedBeyondThreshold;
    bool wasConsumed = m_gestureConsumed;

    // 恢复本次手势的 TraceId (按下/移动/抬起跨多次钩子回调, 期间可能被其它操作改写)
    tools3000::core::TraceId::setCurrent(m_gestureTraceId);

    auto now = std::chrono::steady_clock::now();
    auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(now - m_trackingStartTime).count();

    // 如果连续绘制超过 8 秒（或追踪期间已触发红底三白点无语态）用户才松手：
    // 结束手势，红底 3 个大白点「无语」彩蛋停留并平滑淡出，不执行任何动作，且已消费手势不回放点击
    if (m_speechlessShownDuringTracking || elapsed >= kGestureSpeechlessThresholdMs) {
        LOG_WARN("Gesture exceeded speechless threshold ({}ms) on release; fading out red-dots indicator", elapsed);
        clearTrackingSessionFields();
        m_state = GestureState::Idle;
        if (hasOverlayVisuals()) {
            auto& trail = GestureTrailOverlay::instance();
            if (!overlayWasActivated) {
                trail.beginTrail();
            }
            trail.setRecognized(false);
            trail.endTrail(kGestureSpeechlessMarker);
        }
        return;
    }

    const int64_t endDx = static_cast<int64_t>(event.position.x) - static_cast<int64_t>(startPt.x);
    const int64_t endDy = static_cast<int64_t>(event.position.y) - static_cast<int64_t>(startPt.y);
    const int minSegDist = m_minSegmentDistance.load(std::memory_order_relaxed);
    const int shapeThreshold = m_shapeMatchThreshold.load(std::memory_order_relaxed);
    const double trackingDpiScaleSnap = m_trackingDpiScale;
    const double scaledMinSegPx = m_recognizer.scaledMinSegmentDistancePx();
    const bool exceededThreshold = movedBeyondThresholdSnap ||
                                   (static_cast<double>(endDx * endDx + endDy * endDy) >= scaledMinSegPx * scaledMinSegPx);

    // 生成带边缘与修饰键前缀的手势编码，并确保松手前已按最终活跃 Profile 同步斜向感知提示与预编译模板
    const std::string requiredPrefix = formatFullGestureCode(edgeZoneSnap, gestureModsSnap, triggerSnap, "");
    auto profile = activeProfileSnapshot ? activeProfileSnapshot : resolveProfile(startWindow);
    const auto fallback = m_fallbackProfile ? m_fallbackProfile : getProfile("default");
    if (profile) {
        if (!m_profileResolvedLocally || !m_compiledShapeReady || m_compiledShapePrefix != requiredPrefix) {
            syncRecognizerHintsAndShapeCacheLocked(profile, fallback, requiredPrefix);
        }
    }

    m_recognizer.addPoint(event.position.x, event.position.y);
    const std::vector<TrackPoint> rawPointsSnap = m_recognizer.points();
    const RECT rawBoundsSnap = m_recognizer.rawScreenBounds();
    const bool scribbleCanceled = m_recognizer.isScribbleCanceled();
    auto result = m_recognizer.finalize();
    const bool hasValidResult = result && result->isValid();
    if (scribbleCanceled || (exceededThreshold && !hasValidResult)) {
        wasConsumed = true;
    }

    const bool hasCompiledSnap = m_compiledShapeReady && m_compiledShapePrefix == requiredPrefix;
    const bool compiledHasBareSnap = m_compiledHasBareFallback;
    std::vector<CompiledShapeTemplate> compiledPrimarySnap = std::move(m_compiledPrimaryShapes);
    std::vector<CompiledShapeTemplate> compiledBareSnap = std::move(m_compiledBareShapes);
    std::vector<CompiledNamedShapeTemplate> compiledPrimaryNamedSnap = std::move(m_compiledPrimaryNamedShapes);
    std::vector<CompiledNamedShapeTemplate> compiledBareNamedSnap = std::move(m_compiledBareNamedShapes);

    clearTrackingSessionFields();

    // 中键单击独立精确匹配（支持屏幕四边缘中键单击以及非边缘普通 Middle+Click；
    // 仅当未超移动阈值、未涂抹取消、未执行滚轮/瞬发/停顿取消时触发；
    // 绝不走形状模糊匹配，也绝不回退裸右键；未命中则 100% 透传走下方原生中键点击回放，绝不干扰浏览器中键新标签打开链接）。
    if (!exceededThreshold && !scribbleCanceled && !wasConsumed &&
        triggerSnap == MouseEventType::MiddleDown && profile) {
        const bool isEdgeClick = (edgeZoneSnap != ScreenEdgeZone::None);
        const auto& hook = MouseHook::instance();
        const bool middleTriggerActive =
            (hook.triggerMode() == TriggerMode::MiddleOnly) ||
            ((hook.activeTriggerMask() & GestureTriggerMask::Middle) != 0);
        const bool clickAllowed = isEdgeClick
            ? isEdgeMiddleClickEnabledInProfile(profile, fallback, edgeZoneSnap)
            : (middleTriggerActive &&
               !isTriggerDisabledInProfile(profile, fallback, MouseEventType::MiddleDown, ScreenEdgeZone::None));
        if (clickAllowed) {
            const std::string clickCode = formatFullGestureCode(
                edgeZoneSnap, gestureModsSnap, MouseEventType::MiddleDown, "Click");
            if (const auto matchedClick = lookupExactEdgeClickMapping(profile, fallback, clickCode)) {
                const GestureAction& action = matchedClick->action;
                if (action.type == ActionType::None) {
                    if (isEdgeClick) {
                        LOG_INFO("Gesture edge middle-click matched disabled/no-op action; consumed silently: fullCode={}, profile={}",
                                 clickCode, profile->name());
                        if (overlayWasActivated && hasOverlayVisuals()) {
                            auto& trail = GestureTrailOverlay::instance();
                            trail.setRecognized(false);
                            trail.setLiveAction("");
                            trail.endTrail("");
                        }
                        m_state = GestureState::Idle;
                        return;
                    }
                    LOG_DEBUG("Gesture plain middle-click matched no-op action; reinjecting native middle click: fullCode={}", clickCode);
                } else {
                    LOG_INFO("Gesture middle-click executed: fullCode={}, action={}, profile={}",
                             clickCode, action.name, profile->name());

                    const bool isLiveOsdClickCmd =
                        action.type == ActionType::BuiltinCommand &&
                        (action.builtinCmd == BuiltinCommand::BrightnessUp ||
                         action.builtinCmd == BuiltinCommand::BrightnessDown ||
                         action.builtinCmd == BuiltinCommand::AppVolumeUp ||
                         action.builtinCmd == BuiltinCommand::AppVolumeDown ||
                         action.builtinCmd == BuiltinCommand::AppVolumeMute ||
                         action.builtinCmd == BuiltinCommand::DisableGesturesForCurrentApp);

                    const bool isScreenCaptureClickCmd =
                        action.type == ActionType::BuiltinCommand &&
                        isScreenCaptureBuiltinCommand(action.builtinCmd);

                    if (hasOverlayVisuals()) {
                        auto& trail = GestureTrailOverlay::instance();
                        if (isScreenCaptureClickCmd) {
                            if (overlayWasActivated) {
                                trail.hideImmediateAndSync(80);
                            }
                        } else if (matchedClick->silentToast || isLiveOsdClickCmd) {
                            if (overlayWasActivated) {
                                trail.setLiveAction("");
                                trail.endTrail("");
                            }
                        } else if (m_showActionHint.load(std::memory_order_acquire)) {
                            if (!overlayWasActivated) {
                                trail.beginTrail();
                            }
                            trail.setRecognized(true);
                            trail.endTrail(action.name);
                        } else if (overlayWasActivated) {
                            trail.endTrail("");
                        }
                    }

                    executeActionInternal(
                        action,
                        startWindow,
                        previousForeground,
                        startPt,
                        endPt,
                        true);
                    m_state = GestureState::Idle;
                    return;
                }
            }
            LOG_DEBUG("Gesture middle-click unmatched; reinjecting native middle click: fullCode={}", clickCode);
        }
    }

    // 该边缘仅启用中键单击（未启用边缘滑动）且移动已超阈值：按取消处理，绝不误触发单击或未开启的滑动手势
    if (exceededThreshold && triggerSnap == MouseEventType::MiddleDown && edgeZoneSnap != ScreenEdgeZone::None &&
        !isEdgeMiddleSlideEnabledInProfile(profile, fallback, edgeZoneSnap)) {
        if (overlayWasActivated && hasOverlayVisuals()) {
            GestureTrailOverlay::instance().hide();
        }
        m_state = GestureState::Idle;
        LOG_DEBUG("Gesture edge middle-click canceled after moving beyond threshold without edge slide enabled");
        return;
    }

    const bool hasCompiledNamedShapes = hasCompiledSnap &&
        (!compiledPrimaryNamedSnap.empty() || (compiledHasBareSnap && !compiledBareNamedSnap.empty()));
    const bool allowShapeOnlyFallback =
        !hasValidResult && exceededThreshold && !scribbleCanceled &&
        (shapeThreshold < 100 || hasCompiledNamedShapes) && rawPointsSnap.size() >= 2;

    if (!hasValidResult && !allowShapeOnlyFallback) {
        m_state = GestureState::Idle;
        if (overlayWasActivated && hasOverlayVisuals()) GestureTrailOverlay::instance().hide();
        if (!wasConsumed && downSuppressed) {
            // 轨迹未超过起始阈值且未涂抹取消：视为普通点击，补发被吞掉的触发键点击
            reinjectTriggerClick(triggerSnap, downSuppressed);
            LOG_TRACE("手势追踪结束: 轨迹太短，还原为普通点击");
        } else {
            LOG_DEBUG("Gesture canceled after exceeding threshold/scribble or pass-through trigger; context menu suppressed");
        }
        return;
    }

    const std::string bareCode = hasValidResult ? result->code : std::string{};
    const std::string fullCode = requiredPrefix + bareCode;

    if (hasValidResult) {
        LOG_INFO("手势识别成功: code={}, fullCode={}, arrows={}, 点数={}, 距离={:.0f}px",
                 bareCode, fullCode, result->toArrowString(), result->rawPoints.size(), result->totalDistance);
        LOG_DEBUG("Gesture diagnostic: code={}, fullCode={}, dur={}ms, minSeg={}px, shapeThresh={}%, {}",
                  bareCode, fullCode, elapsed, minSegDist, shapeThreshold, result->formatDiagnosticSummary());
    }

    if (!profile || isTriggerDisabledInProfile(profile, fallback, triggerSnap, edgeZoneSnap)) {
        // 手势在当前窗口被禁用（或该目标配置集显式禁用了本次触发键）→ 仅在未消费且初始按下确被吞没时还原为普通点击
        m_state = GestureState::Idle;
        if (overlayWasActivated && hasOverlayVisuals()) GestureTrailOverlay::instance().endTrail();
        if (!wasConsumed && downSuppressed) {
            reinjectTriggerClick(triggerSnap, downSuppressed);
        }
        LOG_DEBUG("手势在当前窗口被禁用");
        return;
    }

    const bool finalBareFallback = shouldAllowBareRightFallback(profile, fallback, requiredPrefix);
    const auto customShapesSnap = getCustomShapes();
    const ResolvedGestureMatch resolved = resolveGestureMappingWithShapeFallback(
        profile, fallback, fullCode, bareCode, requiredPrefix,
        hasValidResult ? result->rawPoints : rawPointsSnap,
        shapeThreshold, minSegDist,
        hasValidResult ? &result->simplifiedSegments : nullptr,
        trackingDpiScaleSnap,
        hasCompiledSnap ? &compiledPrimarySnap : nullptr,
        (hasCompiledSnap && compiledHasBareSnap) ? &compiledBareSnap : nullptr,
        finalBareFallback,
        hasCompiledSnap ? &compiledPrimaryNamedSnap : nullptr,
        (hasCompiledSnap && compiledHasBareSnap) ? &compiledBareNamedSnap : nullptr,
        &customShapesSnap);

    if (resolved.mapping) {
        const GestureAction& action = resolved.mapping->action;
        const std::string matchedCode = resolved.matchedCode.empty() ? fullCode : resolved.matchedCode;
        if (resolved.isLeadingInertiaTrim) {
            LOG_INFO("Gesture matched via leading-inertia trim: rawCode={}, trimmedCode={}, matchedCode={}, leadingLen={:.0f}px, action={}",
                     bareCode, resolved.trimmedCode, matchedCode, resolved.trimmedLeadingLen, action.name);
        } else if (resolved.isShapeFallback) {
            LOG_INFO("Gesture matched via shape similarity fallback: rawCode={}, matchedCode={}, similarity={}%, runnerUp={}({}%), threshold={}%, action={}",
                     bareCode, matchedCode, resolved.shapeSimilarity,
                     resolved.shapeDiag.top2Code.empty() ? "none" : resolved.shapeDiag.top2Code,
                     resolved.shapeDiag.top2Percent, shapeThreshold, action.name);
        }
        if (action.type == ActionType::None) {
            LOG_INFO("Gesture matched disabled/no-op action; consumed silently: matchedCode={}, profile={}",
                     matchedCode, profile->name());
            // 静默优雅消费：不执行外部动作、不弹 Toast、绝不回放原生右键菜单，已有轨迹柔和中性灰淡出
            if (overlayWasActivated && hasOverlayVisuals()) {
                auto& trail = GestureTrailOverlay::instance();
                trail.setRecognized(false);
                trail.setLiveAction("");
                trail.endTrail("");
            }
            m_state = GestureState::Idle;
            return;
        }
        LOG_INFO("执行手势动作: gesture={}, matchedCode={}, action={}, profile={}",
                 hasValidResult ? result->toArrowString() : matchedCode, matchedCode, action.name, profile->name());

        const bool isLiveOsdStrokeCmd =
            action.type == ActionType::BuiltinCommand &&
            (action.builtinCmd == BuiltinCommand::BrightnessUp ||
             action.builtinCmd == BuiltinCommand::BrightnessDown ||
             action.builtinCmd == BuiltinCommand::AppVolumeUp ||
             action.builtinCmd == BuiltinCommand::AppVolumeDown ||
             action.builtinCmd == BuiltinCommand::AppVolumeMute ||
             action.builtinCmd == BuiltinCommand::DisableGesturesForCurrentApp);

        const bool isScreenCaptureCmd =
            action.type == ActionType::BuiltinCommand &&
            isScreenCaptureBuiltinCommand(action.builtinCmd);

        // B5.4: silentToast 为真或命令自带原生实时 OSD（如亮度/当前应用音量）时静默淡出轨迹；
        // 对截图/录屏类命令，必须跳过淡出动画并执行同步清屏 + DwmFlush 屏障，彻底根绝轨迹残影被截入底图。
        if (hasOverlayVisuals()) {
            auto& trail = GestureTrailOverlay::instance();
            if (isScreenCaptureCmd) {
                trail.hideImmediateAndSync(80);
            } else if (resolved.mapping->silentToast || isLiveOsdStrokeCmd) {
                if (overlayWasActivated) {
                    trail.setLiveAction("");
                    trail.endTrail("");
                }
            } else {
                if (!overlayWasActivated) {
                    trail.beginTrail();
                    if (m_trailVisible.load(std::memory_order_relaxed)) {
                        for (const auto& pt : rawPointsSnap) {
                            trail.addPoint(static_cast<float>(pt.x), static_cast<float>(pt.y));
                        }
                    }
                    trail.setRecognized(true);
                }
                trail.endTrail(action.name);
            }
        }

        std::optional<GestureSpatialContext> spatialCtx;
        if (hasValidResult && result->hasValidScreenBounds()) {
            spatialCtx = result->spatialContext();
        } else if (rawBoundsSnap.right > rawBoundsSnap.left && rawBoundsSnap.bottom > rawBoundsSnap.top) {
            spatialCtx = GestureSpatialContext{rawBoundsSnap, trackingDpiScaleSnap};
        } else if (const RECT fallbackBounds = computeTrackPointsScreenBounds(rawPointsSnap);
                   fallbackBounds.right > fallbackBounds.left && fallbackBounds.bottom > fallbackBounds.top) {
            spatialCtx = GestureSpatialContext{fallbackBounds, trackingDpiScaleSnap};
        }

        executeActionInternal(
            action,
            startWindow,
            previousForeground,
            startPt,
            endPt,
            edgeZoneSnap != ScreenEdgeZone::None,
            std::move(spatialCtx));
    } else {
        // 未绑定：轨迹保持灰色并淡出即可，不再弹出「未绑定」卡片。
        LOG_INFO("未找到手势映射: fullCode={}, bareCode={}", fullCode, bareCode);
        if (shapeThreshold < 100 && !resolved.shapeDiag.top1Code.empty()) {
            LOG_INFO("Gesture unmatched shape diagnostics: rawCode={}, top1={}({}%), top2={}({}%), threshold={}%, ambiguous={}",
                     bareCode, resolved.shapeDiag.top1Code, resolved.shapeDiag.top1Percent,
                     resolved.shapeDiag.top2Code.empty() ? "none" : resolved.shapeDiag.top2Code,
                     resolved.shapeDiag.top2Percent, shapeThreshold,
                     resolved.shapeDiag.rejectedByAmbiguity ? "true" : "false");
        }
        if (overlayWasActivated && hasOverlayVisuals()) {
            GestureTrailOverlay::instance().setRecognized(false);
            GestureTrailOverlay::instance().endTrail();
        }
    }

    m_state = GestureState::Idle;
}

void GestureEngine::executeActionInternal(
    const GestureAction& action,
    HWND startWindow,
    HWND previousForeground,
    POINT startPt,
    POINT endPt,
    bool isEdgeTriggered,
    std::optional<GestureSpatialContext> spatialContext) {
    if (action.type == ActionType::None) {
        LOG_DEBUG("Gesture executeActionInternal skipped no-op ActionType::None");
        return;
    }
    // 屏幕边缘触发的当前应用音量控制：直接锁定前台应用（绝不按屏幕边缘像素命中后台最大化窗口），
    // 并零焦无阻塞异步派发至 WASAPI 引擎，防止边缘滚轮串窗或焦点抖动。
    if (isEdgeTriggered &&
        action.type == ActionType::BuiltinCommand &&
        (action.builtinCmd == BuiltinCommand::AppVolumeUp ||
         action.builtinCmd == BuiltinCommand::AppVolumeDown ||
         action.builtinCmd == BuiltinCommand::AppVolumeMute)) {
        HWND edgeTarget = (previousForeground && IsWindow(previousForeground))
            ? previousForeground
            : GetForegroundWindow();
        enqueueAction(action, m_gestureTraceId, edgeTarget, std::move(spatialContext));
        return;
    }

    HWND keyTarget = nullptr;
    const auto targetMode = m_targetMode.load(std::memory_order_acquire);
    if (isEdgeTriggered) {
        // Issue #359: 屏幕边缘手势优先作用于当前前台窗口，绝不按屏幕边缘 0px 坐标激活背后全屏窗口破坏层叠
        keyTarget = static_cast<HWND>(resolveGestureKeyTarget(
            previousForeground, startWindow, nullptr));
    } else if (targetMode == GestureTargetMode::Foreground) {
        keyTarget = static_cast<HWND>(resolveGestureKeyTarget(
            previousForeground, nullptr, nullptr));
    } else {
        keyTarget = static_cast<HWND>(resolveGestureKeyTarget(
            startWindow, nullptr, nullptr));
    }

    const bool isGlobal = (action.type == ActionType::BuiltinCommand &&
                           (action.builtinCmd == BuiltinCommand::PrevVirtualDesktop ||
                            action.builtinCmd == BuiltinCommand::NextVirtualDesktop ||
                            action.builtinCmd == BuiltinCommand::SwitchDesktop ||
                            action.builtinCmd == BuiltinCommand::ShowDesktop ||
                            action.builtinCmd == BuiltinCommand::TaskView ||
                            action.builtinCmd == BuiltinCommand::LockScreen ||
                            action.builtinCmd == BuiltinCommand::ShowStartMenu ||
                            action.builtinCmd == BuiltinCommand::MediaNext ||
                            action.builtinCmd == BuiltinCommand::MediaPrev ||
                            action.builtinCmd == BuiltinCommand::MediaPlayPause ||
                            action.builtinCmd == BuiltinCommand::VolumeUp ||
                            action.builtinCmd == BuiltinCommand::VolumeDown ||
                            action.builtinCmd == BuiltinCommand::VolumeMute ||
                            action.builtinCmd == BuiltinCommand::BrightnessUp ||
                            action.builtinCmd == BuiltinCommand::BrightnessDown)) ||
                          (action.type == ActionType::SendKeys && action.keyStroke.isGlobalAction());

    if (isGlobal) {
        if (action.type == ActionType::BuiltinCommand &&
            BuiltinCommandDispatcher::instance().hasHandler(action.builtinCmd)) {
            GestureAction act = action;
            const std::string traceId = m_gestureTraceId;
            if (!tools3000::core::MainThreadDispatcher::instance().postDeferred([act, traceId, spatialContext]() {
                    tools3000::core::TraceId::setCurrent(traceId);
                    LOG_DEBUG("手势动作开始执行(输入线程): action={}, type={}, targetHwnd=0x{:X}",
                              act.name, static_cast<int>(act.type), 0);
                    try {
                        tools3000::core::StatsManager::instance().recordFeatureUsage("use_gst");
                        act.execute(nullptr, spatialContext);
                        LOG_DEBUG("手势动作执行完毕: action={}", act.name);
                    } catch (const std::exception& e) {
                        LOG_ERROR("手势动作执行异常: action={}, error={}", act.name, e.what());
                    } catch (...) {
                        LOG_ERROR("手势动作执行未知异常: action={}", act.name);
                    }
                })) {
                enqueueAction(action, m_gestureTraceId, nullptr, std::move(spatialContext));
            }
        } else {
            enqueueAction(action, m_gestureTraceId, nullptr, std::move(spatialContext));
        }
        return;
    }

    if (gestureActionNeedsInputThread(action.type)) {
        GestureAction act = action;
        const std::string traceId = m_gestureTraceId;
        auto selectAndRun = [this, act, startPt, endPt, keyTarget, previousForeground, targetMode, isEdgeTriggered, spatialContext](bool onInputThread) {
            GestureTrailOverlay::instance().yieldZOrderForInput();
            HWND underStart = static_cast<HWND>(
                windowFromPointSkippingGestureOverlay(startPt.x, startPt.y));
            HWND underEnd = static_cast<HWND>(
                windowFromPointSkippingGestureOverlay(endPt.x, endPt.y));
            const int slot = pickEffectiveGestureTargetSlot(
                targetMode,
                isEdgeTriggered,
                underStart != nullptr,
                underEnd != nullptr,
                previousForeground != nullptr);
            HWND hwnd = nullptr;
            if (slot == 0) hwnd = underStart;
            else if (slot == 1) hwnd = underEnd;
            else if (slot == 2) hwnd = previousForeground;
            if (!hwnd) hwnd = keyTarget;
            if (hwnd) {
                std::lock_guard lock(m_mutex);
                m_lastExternalWindow = hwnd;
            }
            LOG_DEBUG("手势选窗: mode={} start=({},{}) end=({},{}) hwnd=0x{:X} class={} exe={}",
                      gestureTargetModeKey(targetMode),
                      startPt.x, startPt.y, endPt.x, endPt.y,
                      reinterpret_cast<uintptr_t>(hwnd),
                      hwnd ? tools3000::core::WinUtils::wstringToUtf8(
                                 tools3000::core::WinUtils::getWindowClassName(hwnd)) : "",
                      hwnd ? tools3000::core::WinUtils::getProcessNameFromWindow(hwnd) : "");
            if (onInputThread) {
                LOG_DEBUG("手势动作开始执行(输入线程): action={}, type={}, targetHwnd=0x{:X}",
                          act.name, static_cast<int>(act.type),
                          reinterpret_cast<uintptr_t>(hwnd));
            } else {
                LOG_DEBUG("手势动作开始执行(后台队列): action={}, type={}, targetHwnd=0x{:X}",
                          act.name, static_cast<int>(act.type),
                          reinterpret_cast<uintptr_t>(hwnd));
            }
            try {
                tools3000::core::StatsManager::instance().recordFeatureUsage("use_gst");
                act.execute(hwnd, spatialContext);
                LOG_DEBUG("手势动作执行完毕: action={}", act.name);
            } catch (const std::exception& e) {
                LOG_ERROR("手势动作执行异常: action={}, error={}", act.name, e.what());
            } catch (...) {
                LOG_ERROR("手势动作执行未知异常: action={}", act.name);
            }
        };

        // 应用级已注册 Handler 的非阻塞内置命令 (如截图/呼出搜索/轮盘) 保持 UI 输入线程即刻响应；
        // SendKeys 及含剪贴板/修饰键等待的键盘合成命令一律进入后台工作线程执行，绝不阻塞消息泵。
        const bool isAppBuiltinWithHandler =
            action.type == ActionType::BuiltinCommand &&
            BuiltinCommandDispatcher::instance().hasHandler(action.builtinCmd);
        if (isAppBuiltinWithHandler) {
            if (!tools3000::core::MainThreadDispatcher::instance().postDeferred(
                    [selectAndRun, traceId]() {
                        tools3000::core::TraceId::setCurrent(traceId);
                        selectAndRun(true);
                    })) {
                if (m_actionWorker.joinable()) {
                    enqueueCustomAction(traceId, [selectAndRun]() { selectAndRun(false); });
                } else {
                    enqueueAction(action, m_gestureTraceId, keyTarget, std::move(spatialContext));
                }
            }
        } else if (m_actionWorker.joinable()) {
            enqueueCustomAction(traceId, [selectAndRun]() { selectAndRun(false); });
        } else {
            enqueueAction(action, m_gestureTraceId, keyTarget, std::move(spatialContext));
        }
    } else {
        enqueueAction(action, m_gestureTraceId, keyTarget, std::move(spatialContext));
    }
}

bool GestureEngine::handleWheelGesture(const MouseEvent& event) {
    const bool isTracking = (m_state.load(std::memory_order_relaxed) != GestureState::Idle);
    if (isTracking && m_pauseCanceledDuringTracking) {
        return false;
    }

    // 等待异步上下文解析就绪 (最多等待 50ms)
    // 仅在手势追踪中才需等待异步上下文解析就绪；
    // 在 Idle 状态下的独立边缘滚轮手势未派发异步上下文任务，跳过 50ms 盲等以杜绝连续滚动时的累积卡顿
    if (isTracking && !m_contextResolved.load(std::memory_order_acquire)) {
        std::unique_lock lock(m_contextResultMutex);
        m_contextResultCv.wait_for(lock, std::chrono::milliseconds(50), [&]() {
            return m_contextResolved.load(std::memory_order_acquire);
        });
    }

    if (isTracking && m_contextResolved.load(std::memory_order_acquire)) {
        AsyncContextResult res;
        {
            std::lock_guard lock(m_contextResultMutex);
            res = m_latestContextResult;
        }
        if (res.disabled) {
            LOG_INFO("手势异步检测命中黑名单或全屏独占，放行滚轮事件");
            return false;
        }
        m_gestureStartWindow = res.targetWindow;
        m_activeProfile = res.profile;
    }

    const std::string bareCode = (event.type == MouseEventType::WheelUp) ? "WheelUp" : "WheelDown";
    const std::string fullCode = formatFullGestureCode(
        m_gestureEdgeZone, m_gestureModifiers, m_activeTriggerDown, bareCode);

    auto profile = m_activeProfile ? m_activeProfile : resolveProfile(m_gestureStartWindow);
    if (!profile) {
        LOG_DEBUG("手势在当前窗口被禁用");
        return false;
    }

    const auto fallback = getProfile("default");
    const std::string wheelPrefix = formatFullGestureCode(
        m_gestureEdgeZone, m_gestureModifiers, m_activeTriggerDown, "");
    const bool allowWheelBareFallback = shouldAllowBareRightFallback(profile, fallback, wheelPrefix);
    const std::optional<GestureMapping> matchedMapping =
        lookupGestureMapping(profile, fallback, fullCode, bareCode, allowWheelBareFallback);
    if (!matchedMapping) {
        LOG_INFO("未找到手势映射: fullCode={}, bareCode={}", fullCode, bareCode);
        return false;
    }

    const GestureAction& action = matchedMapping->action;
    const std::string matchedCode = matchedMapping->gestureCode.empty() ? fullCode : matchedMapping->gestureCode;
    if (action.type == ActionType::None) {
        LOG_INFO("Wheel gesture matched disabled/no-op action; consumed silently: matchedCode={}, profile={}",
                 matchedCode, profile->name());
        if (isTracking) {
            m_wheelExecutedDuringTracking = true;
            m_gestureConsumed = true;
        }
        if (m_trailOverlayActivated && hasOverlayVisuals()) {
            auto& trail = GestureTrailOverlay::instance();
            trail.setRecognized(false);
            trail.setLiveAction("");
            trail.endTrail("");
            m_trailOverlayActivated = false;
        }
        return true;
    }
    LOG_INFO("执行手势动作: gesture={}, matchedCode={}, action={}, profile={}",
             bareCode, matchedCode, action.name, profile->name());

    // 虚拟桌面切换防抖节流：若为虚拟桌面切换命令，设置最小切换时间间隔 (120ms)，
    // 杜绝快速滚轮滚动并发轰炸 Windows DWM / Shell 输入队列导致按键释放丢失与粘滞
    if (action.type == ActionType::BuiltinCommand &&
        (action.builtinCmd == BuiltinCommand::PrevVirtualDesktop ||
         action.builtinCmd == BuiltinCommand::NextVirtualDesktop ||
         action.builtinCmd == BuiltinCommand::SwitchDesktop)) {
        const auto now = std::chrono::steady_clock::now();
        const auto elapsed = std::chrono::duration_cast<std::chrono::milliseconds>(
            now - m_lastDesktopSwitchTime).count();
        if (isDesktopSwitchThrottled(elapsed, 120)) {
            LOG_DEBUG("滚轮切换虚拟桌面节流中 (间隔 {}ms < 120ms)，抑制过频切换", elapsed);
            return true; // 拦截滚轮滚动，防止漏给底层应用，但跳过重复按键注入
        }
        m_lastDesktopSwitchTime = now;
    }

    if (isTracking) {
        m_wheelExecutedDuringTracking = true;
        m_gestureConsumed = true;
    }

    const bool isLiveOsdWheelCmd =
        action.type == ActionType::BuiltinCommand &&
        (action.builtinCmd == BuiltinCommand::BrightnessUp ||
         action.builtinCmd == BuiltinCommand::BrightnessDown ||
         action.builtinCmd == BuiltinCommand::AppVolumeUp ||
         action.builtinCmd == BuiltinCommand::AppVolumeDown ||
         action.builtinCmd == BuiltinCommand::AppVolumeMute);
    if (isLiveOsdWheelCmd) {
        if (isTracking && m_trailOverlayActivated && hasOverlayVisuals()) {
            GestureTrailOverlay::instance().hide();
            m_trailOverlayActivated = false;
        }
    } else if (hasOverlayVisuals()) {
        auto& trail = GestureTrailOverlay::instance();
        if (matchedMapping->silentToast) {
            if (m_trailOverlayActivated) {
                trail.setLiveAction("");
                trail.endTrail("");
                m_trailOverlayActivated = false;
            }
        } else if (m_showActionHint.load(std::memory_order_acquire)) {
            // 无论之前是否激活覆盖层，都先安全开启新 epoch（消除 hideRequested 吞帧与旧轨迹残留）再展示动作提示
            if (!m_trailOverlayActivated) {
                trail.beginTrail();
            }
            trail.endTrail(action.name);
            m_trailOverlayActivated = false;
        } else if (m_trailOverlayActivated) {
            trail.endTrail("");
            m_trailOverlayActivated = false;
        }
    }

    const POINT currentPt = { event.position.x, event.position.y };
    executeActionInternal(
        action,
        m_gestureStartWindow,
        m_previousForeground,
        m_gestureStartPt,
        currentPt,
        m_gestureEdgeZone != ScreenEdgeZone::None);

    return true;
}

void GestureEngine::enqueueAction(
    GestureAction action,
    std::string traceId,
    HWND targetWindow,
    std::optional<GestureSpatialContext> spatialContext) {
    if (!m_actionWorker.joinable()) {
        tools3000::core::TraceId::setCurrent(traceId);
        action.execute(targetWindow, spatialContext);
        return;
    }
    {
        std::lock_guard lock(m_actionMutex);
        // Bound the queue so a stuck external action cannot grow memory forever.
        if (m_actionQueue.size() >= 32) {
            LOG_WARN("手势动作队列已满，丢弃最旧动作");
            m_actionQueue.pop_front();
        }
        m_actionQueue.push_back({std::move(action), std::move(traceId), targetWindow, std::move(spatialContext), nullptr});
    }
    m_actionCv.notify_one();
}

void GestureEngine::enqueueCustomAction(std::string traceId, std::function<void()> task) {
    if (!task) {
        return;
    }
    if (!m_actionWorker.joinable()) {
        tools3000::core::TraceId::setCurrent(traceId);
        task();
        return;
    }
    {
        std::lock_guard lock(m_actionMutex);
        if (m_actionQueue.size() >= 32) {
            LOG_WARN("手势动作队列已满，丢弃最旧动作");
            m_actionQueue.pop_front();
        }
        ActionJob job;
        job.traceId = std::move(traceId);
        job.customTask = std::move(task);
        m_actionQueue.push_back(std::move(job));
    }
    m_actionCv.notify_one();
}

void GestureEngine::actionWorkerLoop(std::stop_token stopToken) {
    while (!stopToken.stop_requested()) {
        ActionJob job;
        {
            std::unique_lock lock(m_actionMutex);
            if (!m_actionCv.wait(lock, stopToken,
                                 [this]() { return !m_actionQueue.empty(); })) {
                break;
            }
            job = std::move(m_actionQueue.front());
            m_actionQueue.pop_front();
        }

        tools3000::core::TraceId::setCurrent(job.traceId);
        if (job.customTask) {
            job.customTask();
            continue;
        }
        LOG_DEBUG("手势动作开始执行(后台队列): action={}, type={}, targetHwnd=0x{:X}",
                  job.action.name, static_cast<int>(job.action.type),
                  reinterpret_cast<uintptr_t>(job.targetWindow));
        try {
            tools3000::core::StatsManager::instance().recordFeatureUsage("use_gst");
            job.action.execute(job.targetWindow, job.spatialContext);
            LOG_DEBUG("手势动作执行完毕: action={}", job.action.name);
        } catch (const std::exception& e) {
            LOG_ERROR("手势动作执行异常: action={}, error={}", job.action.name, e.what());
        } catch (...) {
            LOG_ERROR("手势动作执行未知异常: action={}", job.action.name);
        }
    }
}

// 把被吞掉的触发键点击补发出去 (注入事件会被 MouseHook 忽略, 不会再次触发手势)。
// 用于"没有有效手势/未绑定动作/窗口禁用"时, 让右键(或中键)菜单等正常工作。
void GestureEngine::reinjectTriggerDownOnly(
    MouseEventType trigger,
    bool downWasSuppressed,
    bool hardwareStillPressed) {
    if (!downWasSuppressed || m_suppressReinjectForTesting.load(std::memory_order_relaxed)) {
        return;
    }
    std::array<INPUT, 2> in{};
    const char* btnName = nullptr;
    if (!buildReinjectMouseInputs(trigger, in, btnName)) {
        return;
    }
    const std::string traceId = m_gestureTraceId;
    auto injectDown = [trigger, hardwareStillPressed, in, traceId]() mutable {
        tools3000::core::TraceId::setCurrent(traceId);
        // 防孤立 DOWN 自愈：若异步派发执行时物理按键/触控板已抬起，必须原子配对发送 DOWN+UP，
        // 严禁遗留孤立 DOWN 导致 Windows 内核右键粘滞与精密触控板四指横滑手势失效
        const int vk = physicalVkForTriggerDown(trigger);
        const bool asyncStillHeld = (vk != 0) && ((GetAsyncKeyState(vk) & 0x8000) != 0);
        const bool stillHeld = hardwareStillPressed ||
                               MouseHook::instance().isHardwareButtonPressed(trigger) ||
                               asyncStillHeld;
        SendInput(stillHeld ? 1u : 2u, in.data(), sizeof(INPUT));
    };
    if (!tools3000::core::MainThreadDispatcher::instance().postDeferred(injectDown)) {
        injectDown();
    }
}

void GestureEngine::reinjectTriggerClick(MouseEventType triggerOverride, bool downWasSuppressed) {
    if (!downWasSuppressed || m_suppressReinjectForTesting.load(std::memory_order_relaxed)) {
        return;
    }
    const MouseEventType trigger = (triggerOverride != MouseEventType::Move)
        ? triggerOverride
        : m_activeTriggerDown;
    std::array<INPUT, 2> in{};
    const char* btnName = nullptr;
    if (!buildReinjectMouseInputs(trigger, in, btnName)) {
        return;
    }
    const std::string traceId = m_gestureTraceId;
    auto inject = [this, trigger, in, btnName, traceId](bool splitWithHoldDelay) mutable {
        tools3000::core::TraceId::setCurrent(traceId);
        auto onFailure = [&](UINT sent, DWORD err) {
            LOG_ERROR("补发{}键点击失败: sent={}, error={}", btnName, sent, err);
            POINT curPt{};
            GetCursorPos(&curPt);
            LOG_WARN("Gesture reinject blocked diagnostics: trigger={}, sent={}, err={}, cursor={}",
                     triggerDownToString(trigger), sent, err, formatCursorWindowDiagnostics(curPt));
            const auto outcome = m_reinjectGuard.recordFailure(trigger, GetTickCount64());
            if (outcome.trippedNow) {
                MouseHook::instance().setReinjectBlockedButtonMask(outcome.trippedMask);
                LOG_WARN("Gesture trigger auto-bypassed due to repeated SendInput block: mask=0x{:08X}",
                         outcome.trippedMask);
            }
            if (outcome.shouldNotifyToast) {
                tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
                    tools3000::core::UiI18n::trWCstr(
                        L"检测到系统安全软件或驱动拦截了鼠标模拟输入，已自动恢复原生右键。请将 Tools3000 加入白名单后在手势设置中重新开启。",
                        L"Mouse input replay was blocked by security software or a driver. Native click has been restored automatically. Add Tools3000 to your allowlist and re-enable gestures in Settings.")
                });
            }
        };
        LOG_TRACE("无手势, 补发{}键点击以还原正常操作", btnName);
        if (splitWithHoldDelay) {
            // 两阶段真实按压节奏回放（DOWN -> 10ms -> UP）：避免 Win11 XAML InputSite 丢弃 0ms 合并输入
            const UINT sentDown = SendInput(1, &in[0], sizeof(INPUT));
            if (sentDown != 1) {
                onFailure(sentDown, GetLastError());
                return;
            }
            Sleep(kReinjectClickHoldMs);
            const UINT sentUp = SendInput(1, &in[1], sizeof(INPUT));
            if (sentUp != 1) {
                onFailure(sentUp, GetLastError());
                return;
            }
            m_reinjectGuard.recordSuccess(trigger);
            return;
        }
        const UINT sent = SendInput(2, in.data(), sizeof(INPUT));
        if (sent != 2) {
            onFailure(sent, GetLastError());
            return;
        }
        m_reinjectGuard.recordSuccess(trigger);
    };

    if (m_actionWorker.joinable()) {
        enqueueCustomAction(traceId, [inject]() mutable { inject(true); });
        return;
    }
    if (!tools3000::core::MainThreadDispatcher::instance().postDeferred([inject]() mutable { inject(false); })) {
        LOG_WARN("主线程延迟队列不可用，立即补发触发键点击");
        inject(false);
    }
}

bool GestureEngine::cancelActiveGesture() {
    std::lock_guard lock(m_mutex);
    if (m_screenRecordSuppressRelease) {
        MouseHook::instance().resetTriggerState();
        m_recognizer.reset();
        clearTrackingSessionFieldsLocked();
        m_state = GestureState::Idle;
        clearRockerAndSuffixSessionLocked();
        m_screenRecordSuppressRelease = false;
        m_screenRecordSuppressReleaseActive.store(false, std::memory_order_release);
        restoreStateAfterScreenRecordLocked();
        return true;
    }
    if (m_state.load(std::memory_order_relaxed) == GestureState::Tracking) {
        if (m_screenRecordActive.load(std::memory_order_acquire)) {
            cancelScreenRecordStrokeLocked();
        } else {
            cancelTracking();
        }
        return true;
    }
    MouseHook::instance().resetTriggerState();
    return false;
}

void GestureEngine::cancelTracking() {
    auto& hook = MouseHook::instance();
    auto isPhysicallyStillDown = [&](MouseEventType btn) noexcept -> bool {
        if (!hook.isHardwareButtonPressed(btn)) {
            return false;
        }
        const int vk = physicalVkForTriggerDown(btn);
        return vk != 0 && ((GetAsyncKeyState(vk) & 0x8000) != 0);
    };
    if (!isPhysicallyStillDown(MouseEventType::LeftDown)) m_rightRockerSwallowLeftUp = false;
    if (!isPhysicallyStillDown(MouseEventType::MiddleDown)) {
        m_rightRockerSwallowMiddleUp = false;
        m_leftRockerSwallowMiddleUp = false;
    }
    for (const MouseEventType btn : {MouseEventType::RightDown, MouseEventType::MiddleDown,
                                     MouseEventType::X1Down, MouseEventType::X2Down, MouseEventType::LeftDown}) {
        if (!isPhysicallyStillDown(btn)) {
            m_suffixSwallowUpMask &= static_cast<uint8_t>(~suffixSwallowBitForDown(btn));
        }
    }
    hook.resetTriggerState();
    const bool overlayWasActivated = m_trailOverlayActivated;
    m_recognizer.reset();
    m_leftHoldActive = false;
    m_leftHoldMovedTooFar = false;
    clearTrackingSessionFieldsLocked();
    if (overlayWasActivated && hasOverlayVisuals()) {
        GestureTrailOverlay::instance().hide();
    }
    m_state = GestureState::Idle;
    LOG_INFO("手势追踪已取消");
}

bool GestureEngine::hasExplicitUserProfile(HWND hwnd) const {
    return m_scopeRules.hasExplicitProfileRule(hwnd);
}

void GestureEngine::syncBrowserFallbackRuleState() {
    bool hasBrowserProfile = false;
    {
        std::shared_lock lock(m_profileMutex);
        hasBrowserProfile = m_profiles.contains("browser");
    }
    m_scopeRules.setBrowserFallbackEnabled(hasBrowserProfile);
}

std::optional<GestureProfile> GestureEngine::resolveProfile(HWND hwnd) const {
    auto profileName = m_scopeRules.evaluate(hwnd);

    if (!profileName.has_value()) {
        // 返回 nullopt 表示手势被禁用
        return std::nullopt;
    }

    std::optional<GestureProfile> resolved;
    bool explicitProfileMatched = false;
    {
        std::shared_lock lock(m_profileMutex);
        const auto fallback = m_profiles.find("default");
        if (profileName->empty()) {
            // 空字符串表示使用全局默认
            if (fallback != m_profiles.end()) {
                resolved = fallback->second;
            }
        } else {
            auto it = m_profiles.find(*profileName);
            if (it != m_profiles.end()) {
                resolved = it->second;
                explicitProfileMatched = true;
            } else {
                // 找不到指定 Profile，fallback 到默认
                LOG_WARN("指定的 Profile 不存在: {}, 使用默认 Profile", *profileName);
                if (fallback != m_profiles.end()) {
                    resolved = fallback->second;
                }
            }
        }
    }

    // 专业右键/中键密集软件自动避让（CAD / UG / EDA / 3D）：
    // 仅在未命中用户显式开启对应按键 (Enabled) 的自定义 Profile 时生效，0ms 放行右键与中键（保护视口旋转/平移与命令确认），
    // 同时保留侧键手势与副屏非冲突窗口手势。
    if (resolved && hwnd && m_autoBypassProRightClickApps.load(std::memory_order_acquire)) {
        const std::string exeName = tools3000::core::WinUtils::getProcessNameFromWindow(hwnd);
        if (isProfessionalRightClickAppProcess(exeName)) {
            const bool explicitlyEnabledRight =
                explicitProfileMatched && resolved->getTriggerState("right") == TriggerModeState::Enabled;
            if (!explicitlyEnabledRight && resolved->getTriggerState("right") != TriggerModeState::Disabled) {
                resolved->setTriggerState("right", TriggerModeState::Disabled);
            }
        }
        if (isProfessionalMiddleClickAppProcess(exeName)) {
            const bool explicitlyEnabledMiddle =
                explicitProfileMatched && resolved->getTriggerState("middle") == TriggerModeState::Enabled;
            if (!explicitlyEnabledMiddle && resolved->getTriggerState("middle") != TriggerModeState::Disabled) {
                resolved->setTriggerState("middle", TriggerModeState::Disabled);
            }
        }
    }

    return resolved;
}

// ── 配置持久化 ───────────────────────────────────────────────────────────────

void GestureEngine::loadFromConfig() {
    auto& config = tools3000::core::ConfigManager::instance();

    const bool enabled = config.get<bool>("/gesture/enabled", true);
    m_enabled.store(enabled, std::memory_order_release);
    m_paused.store(false, std::memory_order_release);
    tools3000::core::EventBus::instance().publish(tools3000::core::GesturePauseChangedEvent{!enabled});
    setTriggerButton(config.get<std::string>("/gesture/triggerButton", "right"));
    setTrailVisible(config.get<bool>("/gesture/trailVisible", true));
    setTrailFadeEnabled(config.get<bool>("/gesture/trailFadeEnabled", true));
    setShowActionHint(config.get<bool>("/gesture/showActionHint", true));
    setAutoBypassFullscreen(config.get<bool>("/gesture/autoBypassFullscreen", true));
    setLoopVirtualDesktop(config.get<bool>("/gesture/loopVirtualDesktop", true));
    setAutoBypassProRightClickApps(config.get<bool>("/gesture/autoBypassProRightClickApps", true));
    setTargetMode(config.get<std::string>("/gesture/targetMode", "underPointer"));
    int rawTimeoutMs = config.get<int>("/gesture/initialTimeoutMs", 0);
    if (!config.get<bool>("/gesture/initialTimeoutV2Migrated", false)) {
        if (rawTimeoutMs == 500) {
            rawTimeoutMs = 0;
            config.set<int>("/gesture/initialTimeoutMs", 0);
        }
        config.set<bool>("/gesture/initialTimeoutV2Migrated", true);
    }
    setInitialTimeoutMs(rawTimeoutMs);
    setPauseCancelEnabled(config.get<bool>("/gesture/pauseCancelEnabled", true));
    setPauseCancelMs(config.get<int>("/gesture/pauseCancelMs", kDefaultPauseCancelMs));
    const int legacyMinSeg = config.get<int>("/gesture/recognizer/minSegmentDistance", 24);
    const auto minSegJson = config.get<nlohmann::json>("/gesture/minSegmentDistance");
    const int resolvedMinSeg = minSegJson.is_number_integer()
        ? minSegJson.get<int>()
        : legacyMinSeg;
    setMinSegmentDistance(resolvedMinSeg);
    setShapeMatchThreshold(config.get<int>("/gesture/shapeMatchThreshold", 75));
    setEnableRockerGestures(config.get<bool>("/gesture/enableRockerGestures", true));
    setBypassModifier(config.get<std::string>("/gesture/bypassModifier", "none"));
    setHudPosition(config.get<std::string>("/gesture/hudPosition", "bottom"));
    setCloseTabFallbackPolicy(config.get<std::string>("/gesture/closeTabFallbackPolicy", "passthrough"));

    // 加载 Profile
    std::unordered_map<std::string, GestureProfile> loadedProfiles;
    loadedProfiles.emplace("default", GestureProfile::createDefaultGlobal());
    loadedProfiles.emplace("browser", GestureProfile::createBrowserProfile());
    loadedProfiles.emplace("special_desktop", GestureProfile::createDesktopProfile());
    loadedProfiles.emplace("special_taskbar", GestureProfile::createTaskbarProfile());
    auto profilesJson = config.get<nlohmann::json>("/gesture/profiles");
    const bool hadSavedProfiles = profilesJson.is_array();
    if (hadSavedProfiles) {
        for (const auto& pj : profilesJson) {
            auto profile = GestureProfile::fromJson(pj);
            if (!profile.name().empty()) {
                loadedProfiles.insert_or_assign(profile.name(), std::move(profile));
            }
        }
    }
    auto persistMigratedProfiles = [&]() {
        if (!hadSavedProfiles) return;
        nlohmann::json updatedProfiles = nlohmann::json::array();
        for (const auto& [_, prof] : loadedProfiles) updatedProfiles.push_back(prof.toJson());
        config.set<nlohmann::json>("/gesture/profiles", updatedProfiles);
    };
    auto injectDefaultPresets = [&](std::initializer_list<const char*> codes) -> bool {
        bool injected = false;
        if (auto itDef = loadedProfiles.find("default"); itDef != loadedProfiles.end()) {
            const GestureProfile freshDefault = GestureProfile::createDefaultGlobal();
            for (const char* code : codes) {
                if (!itDef->second.hasGesture(code)) {
                    if (auto preset = freshDefault.findMapping(code)) {
                        preset->enabled = true;
                        itDef->second.addMapping(*preset);
                        injected = true;
                    }
                }
            }
        }
        return injected;
    };
    if (!config.get<bool>("/gesture/edgeBrightnessPresetV1Migrated", false)) {
        const bool injected = injectDefaultPresets({"LeftEdge+WheelUp", "LeftEdge+WheelDown"});
        config.set<bool>("/gesture/edgeBrightnessPresetV1Migrated", true);
        if (injected) persistMigratedProfiles();
    }
    if (!config.get<bool>("/gesture/edgeAppVolumePresetV1Migrated", false)) {
        const bool injected = injectDefaultPresets({"RightEdge+WheelUp", "RightEdge+WheelDown", "RightEdge+L"});
        config.set<bool>("/gesture/edgeAppVolumePresetV1Migrated", true);
        if (injected) persistMigratedProfiles();
    }
    if (!config.get<bool>("/gesture/rockerPresetsV1Migrated", false)) {
        const bool injected = injectDefaultPresets({kRockerCodeRightLeft, kRockerCodeLeftRight, kRockerCodeRightMiddle});
        config.set<bool>("/gesture/rockerPresetsV1Migrated", true);
        if (injected) persistMigratedProfiles();
    }
    if (!config.get<bool>("/gesture/taskbarRightClickPassthroughV1Migrated", false)) {
        bool migratedTaskbar = false;
        if (auto itTaskbar = loadedProfiles.find("special_taskbar"); itTaskbar != loadedProfiles.end()) {
            if (itTaskbar->second.getTriggerState("right") == TriggerModeState::Default) {
                itTaskbar->second.setTriggerState("right", TriggerModeState::Disabled);
                migratedTaskbar = true;
            }
        }
        config.set<bool>("/gesture/taskbarRightClickPassthroughV1Migrated", true);
        if (migratedTaskbar) persistMigratedProfiles();
    }
    if (!config.get<bool>("/gesture/quickTranslateDefaultV1Migrated", false)) {
        const bool injected = injectDefaultPresets({"L-R-D"});
        config.set<bool>("/gesture/quickTranslateDefaultV1Migrated", true);
        if (injected) persistMigratedProfiles();
    }
    if (!config.get<bool>("/gesture/goldenPresetsV170Migrated", false)) {
        const bool migratedGolden = injectDefaultPresets({
            "U+WheelUp", "U+WheelDown", "U+MClick",
            "L+LClick", "R+LClick", "U+LClick", "D+LClick",
            "R+WheelUp", "R+WheelDown", "LButton+MClick",
            "BottomEdge+WheelUp", "BottomEdge+WheelDown",
            "TopEdge+WheelUp", "TopEdge+WheelDown", "Middle+U", "Middle+D"
        });
        if (hadSavedProfiles && migratedGolden) {
            if (auto itDef = loadedProfiles.find("default"); itDef != loadedProfiles.end()) {
                itDef->second.reorderMappings({
                    "L", "R", "WheelUp", "WheelDown",
                    "U+WheelUp", "U+WheelDown", "L+LClick", "R+LClick",
                    "RButton+LClick", "LButton+RClick", "RButton+MClick", "LButton+MClick",
                    "BottomEdge+WheelUp", "BottomEdge+WheelDown",
                    "TopEdge+WheelUp", "TopEdge+WheelDown",
                    "Middle+L", "Middle+R", "Middle+U", "Middle+D"
                });
            }
        }
        config.set<bool>("/gesture/goldenPresetsV170Migrated", true);
        if (migratedGolden) persistMigratedProfiles();
    }
    if (!config.get<bool>("/gesture/browserProfileDRFixV1719Migrated", false)) {
        bool migratedBrowserDR = false;
        if (auto itBrowser = loadedProfiles.find("browser"); itBrowser != loadedProfiles.end()) {
            migratedBrowserDR = migrateLegacyBrowserProfileDR(itBrowser->second);
        }
        config.set<bool>("/gesture/browserProfileDRFixV1719Migrated", true);
        if (migratedBrowserDR) persistMigratedProfiles();
    }
    if (!config.get<bool>("/gesture/emptySpaceDoubleClickPresetsV1Migrated", false)) {
        const bool migratedDbl = migrateEmptySpaceDoubleClickPresets(loadedProfiles);
        config.set<bool>("/gesture/emptySpaceDoubleClickPresetsV1Migrated", true);
        if (migratedDbl) persistMigratedProfiles();
    }

    // 加载用户自定义自由形状 (/gesture/customShapes)
    std::vector<CustomGestureShape> loadedShapes;
    auto customShapesJson = config.get<nlohmann::json>("/gesture/customShapes");
    if (customShapesJson.is_array()) {
        std::unordered_set<std::string> seenIds;
        for (const auto& item : customShapesJson) {
            if (loadedShapes.size() >= kMaxCustomGestureShapes) break;
            if (auto parsed = customGestureShapeFromJson(item)) {
                if (seenIds.insert(parsed->id).second) {
                    loadedShapes.push_back(std::move(*parsed));
                }
            }
        }
    }
    const auto loadedCount = loadedProfiles.size();
    {
        std::unique_lock lock(m_profileMutex);
        m_profiles = std::move(loadedProfiles);
        m_customShapes = std::move(loadedShapes);
    }
    syncBrowserFallbackRuleState();
    syncTriggerMask();
    LOG_INFO("从配置加载手势配置集, 数量={}", loadedCount);

    // 加载作用域规则
    auto rulesJson = config.get<nlohmann::json>("/gesture/scopeRules");
    m_scopeRules.loadFromJson(rulesJson);

    // 加载识别器参数（以 /gesture/minSegmentDistance 为唯一权威源，禁止遗留键反向覆盖）
    RecognizerConfig recognizerConfig;
    recognizerConfig.minSegmentDistance = m_minSegmentDistance.load(std::memory_order_acquire);
    recognizerConfig.samplingInterval = config.get<int>("/gesture/recognizer/samplingInterval", 2);
    recognizerConfig.angleToleranceDeg = config.get<double>("/gesture/recognizer/angleTolerance", 22.5);
    recognizerConfig.maxDirections = config.get<int>("/gesture/recognizer/maxDirections", 10);
    recognizerConfig.enableScribbleCancel = config.get<bool>("/gesture/enableScribbleCancel", true);
    setRecognizerConfig(recognizerConfig);
    refreshForegroundBypass();
}

bool GestureEngine::saveToConfig() {
    auto& config = tools3000::core::ConfigManager::instance();
    const auto recCfg = recognizerConfig();

    // 保存 Profile 与自定义自由形状
    auto profiles = getProfiles();
    nlohmann::json profilesJson = nlohmann::json::array();
    for (const auto& profile : profiles) profilesJson.push_back(profile.toJson());
    auto customShapes = getCustomShapes();
    nlohmann::json customShapesJson = nlohmann::json::array();
    for (const auto& shape : customShapes) customShapesJson.push_back(customGestureShapeToJson(shape));
    // RFC 7396 语义安全（Issue #416 审计）：profiles / customShapes / scopeRules 均为 JSON 数组
    // （RFC 7396 对数组执行整数组原子替换，删除配置集/触发态键/作用域规则不会幽灵复活），其余全部为固定标量，
    // 外层 mergePatch 仅用于保留 /gesture/hotCorners 等同级兄弟节。
    const bool saved = config.mergePatch({
        {"gesture", {
            {"profiles", profilesJson},
            {"customShapes", customShapesJson},
            {"scopeRules", m_scopeRules.toJson()},
            {"paused", false},
            {"enabled", m_enabled.load(std::memory_order_acquire)},
            {"triggerButton", triggerButton()},
            {"trailVisible", m_trailVisible.load()},
            {"trailFadeEnabled", m_trailFadeEnabled.load()},
            {"showActionHint", m_showActionHint.load()},
            {"autoBypassFullscreen", m_autoBypassFullscreen.load()},
            {"loopVirtualDesktop", m_loopVirtualDesktop.load(std::memory_order_acquire)},
            {"autoBypassProRightClickApps", m_autoBypassProRightClickApps.load()},
            {"enableScribbleCancel", recCfg.enableScribbleCancel},
            {"targetMode", targetMode()},
            {"initialTimeoutMs", m_initialTimeoutMs.load()},
            {"pauseCancelEnabled", m_pauseCancelEnabled.load()},
            {"pauseCancelMs", m_pauseCancelMs.load()},
            {"minSegmentDistance", m_minSegmentDistance.load()},
            {"shapeMatchThreshold", m_shapeMatchThreshold.load()},
            {"enableRockerGestures", m_enableRockerGestures.load(std::memory_order_acquire)},
            {"bypassModifier", bypassModifier()},
            {"hudPosition", hudPosition()},
            {"closeTabFallbackPolicy", closeTabFallbackPolicy()}
        }}
    }, "/gesture");

    refreshForegroundBypass();
    if (saved) LOG_INFO("手势配置已保存");
    else LOG_ERROR("手势配置持久化失败");
    return saved;
}

uint32_t GestureEngine::computeTriggerMask() const {
    std::shared_lock lock(m_profileMutex);

    // 单一事实源：仅读取持久化的顶层主触发键意图 m_configuredTriggerMode，
    // 绝不读取被 syncTriggerMask() 动态升格后的 MouseHook::triggerMode()，彻底消除“只升不降”棘轮死锁。
    const auto mode = m_configuredTriggerMode.load(std::memory_order_acquire);

    auto itDefault = m_profiles.find("default");
    const GestureProfile* defaultProf = (itDefault != m_profiles.end()) ? &itDefault->second : nullptr;

    auto hasEnabledMappingForButton = [&](const std::string& triggerKey,
                                          std::string_view tokenUpper) -> bool {
        for (const auto& [name, prof] : m_profiles) {
            if (prof.getTriggerState(triggerKey) == TriggerModeState::Disabled) {
                continue;
            }
            for (const auto& m : prof.getMappings()) {
                if (!m.enabled || m.action.type == ActionType::None) continue;
                const std::string upper = toUpperAscii(m.gestureCode);
                const bool hasEdgePrefix =
                    upper.rfind("TOPEDGE+", 0) == 0 ||
                    upper.rfind("BOTTOMEDGE+", 0) == 0 ||
                    upper.rfind("LEFTEDGE+", 0) == 0 ||
                    upper.rfind("RIGHTEDGE+", 0) == 0;
                // 屏幕边缘规则统一由各自边缘开关管控，绝不反向拉起全局中键/侧键
                if (hasEdgePrefix) continue;
                if (upper.rfind(tokenUpper, 0) == 0 ||
                    upper.find(std::string("+") + std::string(tokenUpper)) != std::string::npos) return true;
            }
        }
        return false;
    };
    auto hasEnabledMappingForEdge = [&](const char* edgeKey) -> bool {
        for (const auto& [name, prof] : m_profiles) {
            if (prof.getTriggerState(edgeKey) == TriggerModeState::Disabled) continue;
            for (const auto& m : prof.getMappings()) {
                if (!m.enabled || m.action.type == ActionType::None) continue;
                if (requiredEdgeTriggerKeyForUpperCode(toUpperAscii(m.gestureCode)) == edgeKey) return true;
            }
        }
        return false;
    };

    auto isTriggerEnabled = [&](const std::string& key, bool defaultVal) -> bool {
        // 1. 如果任何配置集显式启用了该触发方式，底层钩子必须放行该按键/边缘
        for (const auto& [name, prof] : m_profiles) {
            if (prof.getTriggerState(key) == TriggerModeState::Enabled) {
                return true;
            }
        }
        // 2. 如果默认配置集显式禁用了该触发方式，则禁用
        if (defaultProf && defaultProf->getTriggerState(key) == TriggerModeState::Disabled) {
            return false;
        }
        // 3. 否则根据默认值判定
        return defaultVal;
    };

    uint32_t mask = GestureTriggerMask::None;

    // 仅当顶层配置显式指定为单键非右键模式时才默认关闭右键；
    // 中键 / X1 / X2 不再因历史配置中的 "all"/"both" 被无差别拉入拦截，仅在显式启用、单键主模式或存在有效前缀映射时开启。
    const bool defaultRight =
        (mode != TriggerMode::MiddleOnly && mode != TriggerMode::X1Only && mode != TriggerMode::X2Only);
    const bool defaultMiddle =
        (mode == TriggerMode::MiddleOnly) ||
        hasEnabledMappingForButton("middle", "MIDDLE+");
    const bool defaultX1 =
        (mode == TriggerMode::X1Only) ||
        hasEnabledMappingForButton("xbutton1", "X1+");
    const bool defaultX2 =
        (mode == TriggerMode::X2Only) ||
        hasEnabledMappingForButton("xbutton2", "X2+");
    const bool defaultLeft = false;

    struct TriggerBitEntry { const char* key; uint32_t bit; bool defaultVal; };
    const TriggerBitEntry entries[] = {
        {"right", GestureTriggerMask::Right, defaultRight},
        {"middle", GestureTriggerMask::Middle, defaultMiddle},
        {"xbutton1", GestureTriggerMask::X1, defaultX1},
        {"xbutton2", GestureTriggerMask::X2, defaultX2},
        {"left", GestureTriggerMask::Left, defaultLeft},
        {"edge_top_slide", GestureTriggerMask::EdgeTopSlide, hasEnabledMappingForEdge("edge_top_slide")},
        {"edge_bottom_slide", GestureTriggerMask::EdgeBottomSlide, hasEnabledMappingForEdge("edge_bottom_slide")},
        {"edge_left_slide", GestureTriggerMask::EdgeLeftSlide, hasEnabledMappingForEdge("edge_left_slide")},
        {"edge_right_slide", GestureTriggerMask::EdgeRightSlide, hasEnabledMappingForEdge("edge_right_slide")},
        {"edge_top_wheel", GestureTriggerMask::EdgeTopWheel, hasEnabledMappingForEdge("edge_top_wheel")},
        {"edge_bottom_wheel", GestureTriggerMask::EdgeBottomWheel, hasEnabledMappingForEdge("edge_bottom_wheel")},
        {"edge_left_wheel", GestureTriggerMask::EdgeLeftWheel, hasEnabledMappingForEdge("edge_left_wheel")},
        {"edge_right_wheel", GestureTriggerMask::EdgeRightWheel, hasEnabledMappingForEdge("edge_right_wheel")},
        {"edge_top_middle_click", GestureTriggerMask::EdgeTopMiddleClick, hasEnabledMappingForEdge("edge_top_middle_click")},
        {"edge_bottom_middle_click", GestureTriggerMask::EdgeBottomMiddleClick, hasEnabledMappingForEdge("edge_bottom_middle_click")},
        {"edge_left_middle_click", GestureTriggerMask::EdgeLeftMiddleClick, hasEnabledMappingForEdge("edge_left_middle_click")},
        {"edge_right_middle_click", GestureTriggerMask::EdgeRightMiddleClick, hasEnabledMappingForEdge("edge_right_middle_click")},
        {"edge_top_right", GestureTriggerMask::EdgeTopRight, false},
        {"edge_top_middle", GestureTriggerMask::EdgeTopMiddle, false},
        {"edge_top_left", GestureTriggerMask::EdgeTopLeft, false},
    };
    for (const auto& entry : entries) {
        if (isTriggerEnabled(entry.key, entry.defaultVal)) mask |= entry.bit;
    }
    return mask;
}

uint32_t GestureEngine::computeBoundStrokeSuffixMask() const {
    std::shared_lock lock(m_profileMutex);
    uint32_t mask = StrokeSuffixMask::None;
    for (const auto& [name, prof] : m_profiles) {
        (void)name;
        for (const auto& m : prof.getMappings()) {
            if (!m.enabled || m.action.type == ActionType::None) continue;
            std::string_view withoutSuffix;
            const std::string_view suffix = extractStrokeSuffixFromCode(m.gestureCode, withoutSuffix);
            if (!suffix.empty()) mask |= strokeSuffixMaskBitForName(suffix);
        }
    }
    return mask;
}

void GestureEngine::syncTaskbarBypass() {
    const auto evalTaskbar = m_scopeRules.evaluateWindow(nullptr, L"explorer.exe", L"Shell_TrayWnd", false, true);
    const auto evalDesktop = m_scopeRules.evaluateWindow(nullptr, L"explorer.exe", L"Progman", true, false);
    const auto exceptions = tools3000::core::ConfigManager::instance().get<nlohmann::json>(
        "/gesture/exceptions", nlohmann::json::array());
    SpecialTargetBypassState tb{};
    SpecialTargetBypassState dk{};
    {
        std::shared_lock lock(m_profileMutex);
        tb = resolveSpecialTargetBypass(evalTaskbar, exceptions, "Shell_TrayWnd", "Shell_SecondaryTrayWnd",
                                        m_profiles, "special_taskbar", true);
        dk = resolveSpecialTargetBypass(evalDesktop, exceptions, "Progman", "WorkerW",
                                        m_profiles, "special_desktop", false);
    }
    auto& hook = MouseHook::instance();
    hook.setTaskbarBypassState(tb.right, tb.middle, tb.all);
    hook.setDesktopBypassState(dk.right, dk.middle, dk.all);
    if (m_lastTaskbarBypassState.exchange(tb.encoded(), std::memory_order_acq_rel) != tb.encoded()) {
        LOG_DEBUG("Taskbar gesture bypass synced: right={}, middle={}, all={}", tb.right, tb.middle, tb.all);
    }
    if (m_lastDesktopBypassState.exchange(dk.encoded(), std::memory_order_acq_rel) != dk.encoded()) {
        LOG_DEBUG("Desktop gesture bypass synced: right={}, middle={}, all={}", dk.right, dk.middle, dk.all);
    }
}

void GestureEngine::syncTriggerMask() {
    if (m_screenRecordActive.load(std::memory_order_acquire) ||
        m_screenRecordSuppressReleaseActive.load(std::memory_order_acquire)) {
        return;
    }
    const uint32_t mask = computeTriggerMask();
    auto& hook = MouseHook::instance();

    // 单一事实源双向校准：按有效触发掩码同步底层 MouseHook 的 TriggerMode（可升也可降），
    // 绝不反写污染 m_configuredTriggerMode，确保删除所有中键手势或禁用后底层钩子立即回收拦截权。
    const auto curMode = hook.triggerMode();
    const bool needRight = (mask & GestureTriggerMask::Right) != 0;
    const bool needMiddle = (mask & GestureTriggerMask::Middle) != 0;
    const bool needX1 = (mask & GestureTriggerMask::X1) != 0;
    const bool needX2 = (mask & GestureTriggerMask::X2) != 0;
    const bool needEdge = (mask & GestureTriggerMask::AnyEdge) != 0;

    const int activeBtnCount =
        (needRight ? 1 : 0) + (needMiddle ? 1 : 0) + (needX1 ? 1 : 0) + (needX2 ? 1 : 0);
    TriggerMode reconciled = m_configuredTriggerMode.load(std::memory_order_acquire);
    if (activeBtnCount == 1 && !needEdge) {
        if (needRight) reconciled = TriggerMode::RightOnly;
        else if (needMiddle) reconciled = TriggerMode::MiddleOnly;
        else if (needX1) reconciled = TriggerMode::X1Only;
        else if (needX2) reconciled = TriggerMode::X2Only;
    } else if (activeBtnCount > 1 || (needEdge && (needMiddle || needX1 || needX2))) {
        reconciled = TriggerMode::All;
    } else if (activeBtnCount == 1 && needEdge) {
        if (needRight) reconciled = TriggerMode::RightOnly;
        else reconciled = TriggerMode::All;
    }

    if (curMode != reconciled) {
        hook.setTriggerMode(reconciled);
        LOG_INFO("手势触发模式已按触发掩码自动同步: mode={}, mask=0x{:08X}",
                 static_cast<int>(reconciled), mask);
    }

    hook.setActiveTriggerMask(mask);
    hook.setBoundStrokeSuffixMask(computeBoundStrokeSuffixMask());
    clearReinjectCircuitBreaker();
    syncRockerHookState();
    syncTaskbarBypass();
    syncLeftDoubleClickHookState();
    LOG_INFO("手势触发掩码已同步: 0x{:08X}", mask);
}

GestureEngine::QuickDisableAppResult GestureEngine::applyProcessDisableRule(
    std::vector<ScopeRule>& rules,
    std::string_view rawProcessName) {
    QuickDisableAppResult res;
    std::string proc(rawProcessName);
    while (!proc.empty() && std::isspace(static_cast<unsigned char>(proc.front()))) proc.erase(proc.begin());
    while (!proc.empty() && std::isspace(static_cast<unsigned char>(proc.back()))) proc.pop_back();
    if (proc.empty()) {
        res.status = QuickDisableAppResult::Status::UnknownProcess;
        return res;
    }

    auto toLowerAscii = [](std::string_view s) {
        std::string out;
        out.reserve(s.size());
        for (unsigned char c : s) {
            out.push_back(static_cast<char>(std::tolower(c)));
        }
        return out;
    };

    const std::string procLower = toLowerAscii(proc);
    // 防误锁 Tools3000 自身进程
    if (procLower == "tools3000.exe" || procLower == "tools3000_windowkit.exe" ||
        procLower == "tools3000_viewer.exe" || procLower == "tools3000_service.exe") {
        res.status = QuickDisableAppResult::Status::ProtectedWindow;
        res.processName = proc;
        return res;
    }

    std::string displayName = proc;
    if (displayName.size() > 4 &&
        toLowerAscii(std::string_view(displayName).substr(displayName.size() - 4)) == ".exe") {
        displayName.resize(displayName.size() - 4);
    }
    res.processName = proc;
    res.displayName = displayName.empty() ? proc : displayName;

    for (auto& existing : rules) {
        if (!existing.windowClass.empty() || existing.windowHandle != nullptr) {
            continue;
        }
        if (existing.matchMode != MatchMode::Exact) {
            continue;
        }
        if (toLowerAscii(existing.processName) == procLower) {
            if (existing.enabled && existing.effect == RuleEffect::Disable) {
                res.status = QuickDisableAppResult::Status::AlreadyDisabled;
                return res;
            }
            existing.enabled = true;
            existing.effect = RuleEffect::Disable;
            existing.profileName.clear();
            if (existing.name.empty()) {
                existing.name = res.displayName;
            }
            res.status = QuickDisableAppResult::Status::Updated;
            return res;
        }
    }

    ScopeRule rule;
    rule.id = "rule_quick_disable_" + std::to_string(GetTickCount64());
    rule.name = res.displayName;
    rule.enabled = true;
    rule.processName = proc;
    rule.windowClass.clear();
    rule.matchMode = MatchMode::Exact;
    rule.effect = RuleEffect::Disable;
    rule.profileName.clear();
    rules.push_back(std::move(rule));
    res.status = QuickDisableAppResult::Status::Added;
    return res;
}

GestureEngine::QuickDisableAppResult GestureEngine::disableGesturesForWindowApp(HWND targetWindow) {
    QuickDisableAppResult res;
    HWND root = (targetWindow && IsWindow(targetWindow))
        ? GetAncestor(targetWindow, GA_ROOT)
        : nullptr;
    if (!root || !IsWindow(root)) {
        HWND fg = GetForegroundWindow();
        root = (fg && IsWindow(fg)) ? GetAncestor(fg, GA_ROOT) : nullptr;
    }
    if (!root || !IsWindow(root)) {
        res.status = QuickDisableAppResult::Status::UnknownProcess;
        return res;
    }
    if (tools3000::core::isProtectedSystemShellWindow(root)) {
        res.status = QuickDisableAppResult::Status::ProtectedWindow;
        return res;
    }

    DWORD pid = 0;
    GetWindowThreadProcessId(root, &pid);
    if (pid == GetCurrentProcessId()) {
        res.status = QuickDisableAppResult::Status::ProtectedWindow;
        return res;
    }

    const auto winInfo = m_scopeRules.getWindowInfo(root);
    const std::string procUtf8 = tools3000::core::WinUtils::wstringToUtf8(winInfo.processName);
    if (procUtf8.empty()) {
        res.status = QuickDisableAppResult::Status::UnknownProcess;
        return res;
    }

    const auto previousRules = m_scopeRules.getRules();
    std::vector<ScopeRule> nextRules = previousRules;
    res = applyProcessDisableRule(nextRules, procUtf8);
    if (res.status != QuickDisableAppResult::Status::Added &&
        res.status != QuickDisableAppResult::Status::Updated) {
        return res;
    }

    m_scopeRules.clearRules();
    m_scopeRules.addRules(nextRules);
    if (!saveToConfig()) {
        m_scopeRules.clearRules();
        m_scopeRules.addRules(previousRules);
        refreshForegroundBypass();
        res.status = QuickDisableAppResult::Status::PersistFailed;
        return res;
    }

    refreshForegroundBypass(root);
    LOG_INFO("[Gesture] Quick-disabled gestures for app: process='{}', status={}",
             res.processName, static_cast<int>(res.status));
    return res;
}

}  // namespace tools3000::gesture
