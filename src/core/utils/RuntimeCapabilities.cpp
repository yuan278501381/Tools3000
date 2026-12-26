// ─────────────────────────────────────────────────────────────────────────────
// RuntimeCapabilities.cpp — 全局运行期环境能力单一事实源实现
//
// 零重型 DLL 预载保证:
//   本编译单元严禁调用 LoadLibrary 加载 d3d11.dll / dxgi.dll / avcodec / opencv /
//   directml / clr 等重型或 /DELAYLOAD 模块，冷启动与 WM_SETTINGCHANGE / WM_DISPLAYCHANGE
//   刷新仅执行亚毫秒级 ntdll!RtlGetVersion、RegGetValueW、SystemParametersInfoW 与
//   GetSystemMetrics 查询。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/RuntimeCapabilities.h"
#include "core/utils/WinUtils.h"
#include "core/logger/Logger.h"

#include <windows.h>
#include <dwmapi.h>

#include <algorithm>
#include <atomic>
#include <charconv>
#include <cmath>
#include <mutex>
#include <string>
#include <string_view>

namespace tools3000::core {

namespace {

using namespace runtime_capabilities_constants;

constexpr const wchar_t* kRegPersonalizeSubKey =
    L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
constexpr const wchar_t* kRegEnableTransparencyValue = L"EnableTransparency";
constexpr const wchar_t* kRegAccessibilitySubKey = L"Software\\Microsoft\\Accessibility";
constexpr const wchar_t* kRegTextScaleFactorValue = L"TextScaleFactor";
constexpr DWORD kEnvStackBufferChars = 128u;
constexpr float kPercentDivisor = 100.0f;

std::string_view trimAsciiWhitespace(std::string_view sv) noexcept {
    size_t start = 0;
    size_t end = sv.size();
    while (start < end) {
        const unsigned char c = static_cast<unsigned char>(sv[start]);
        if (c == ' ' || c == '\t' || c == '\r' || c == '\n') {
            ++start;
        } else {
            break;
        }
    }
    while (end > start) {
        const unsigned char c = static_cast<unsigned char>(sv[end - 1]);
        if (c == ' ' || c == '\t' || c == '\r' || c == '\n') {
            --end;
        } else {
            break;
        }
    }
    return sv.substr(start, end - start);
}

std::string toLowerAscii(std::string_view sv) {
    std::string out;
    out.reserve(sv.size());
    for (char ch : sv) {
        if (ch >= 'A' && ch <= 'Z') {
            out.push_back(static_cast<char>(ch - 'A' + 'a'));
        } else {
            out.push_back(ch);
        }
    }
    return out;
}

bool parseEnvBool(const std::optional<std::string>& raw) {
    if (!raw.has_value()) {
        return false;
    }
    const std::string_view trimmed = trimAsciiWhitespace(*raw);
    if (trimmed.empty()) {
        return false;
    }
    const std::string lower = toLowerAscii(trimmed);
    return lower == "1" || lower == "true" || lower == "yes" || lower == "on";
}

std::optional<float> parseEnvTextScale(const std::optional<std::string>& raw) {
    if (!raw.has_value()) {
        return std::nullopt;
    }
    const std::string_view trimmed = trimAsciiWhitespace(*raw);
    if (trimmed.empty()) {
        return std::nullopt;
    }
    double parsed = 0.0;
    const char* begin = trimmed.data();
    const char* end = trimmed.data() + trimmed.size();
    const auto [ptr, ec] = std::from_chars(begin, end, parsed);
    if (ec != std::errc{} || ptr != end || !std::isfinite(parsed)) {
        return std::nullopt;
    }
    return std::clamp(static_cast<float>(parsed), kMinTextScaleFactor, kMaxTextScaleFactor);
}

std::optional<std::string> readWin32EnvVar(const char* name) {
    if (!name || *name == '\0') {
        return std::nullopt;
    }
    char stackBuf[kEnvStackBufferChars]{};
    const DWORD len = GetEnvironmentVariableA(name, stackBuf, kEnvStackBufferChars);
    if (len == 0) {
        return std::nullopt;
    }
    if (len < kEnvStackBufferChars) {
        return std::string(stackBuf, len);
    }
    std::string dynamicBuf(len, '\0');
    const DWORD copied = GetEnvironmentVariableA(name, dynamicBuf.data(), len);
    if (copied == 0 || copied >= len) {
        return std::nullopt;
    }
    dynamicBuf.resize(copied);
    return dynamicBuf;
}

float clampTextScale(float rawScale) noexcept {
    if (!std::isfinite(rawScale)) {
        return kDefaultTextScaleFactor;
    }
    return std::clamp(rawScale, kMinTextScaleFactor, kMaxTextScaleFactor);
}

void probeOsVersionInfo(uint32_t& outMajor,
                        uint32_t& outMinor,
                        uint32_t& outBuild,
                        bool& outIsServer) noexcept {
    outMajor = 10u;
    outMinor = 0u;
    outBuild = 0u;
    outIsServer = false;

    HMODULE hNtdll = GetModuleHandleW(L"ntdll.dll");
    if (!hNtdll) {
        return;
    }
    using RtlGetVersionFn = LONG(WINAPI*)(PRTL_OSVERSIONINFOW);
    const auto fn = reinterpret_cast<RtlGetVersionFn>(GetProcAddress(hNtdll, "RtlGetVersion"));
    if (!fn) {
        return;
    }
    RTL_OSVERSIONINFOEXW info{};
    info.dwOSVersionInfoSize = sizeof(info);
    if (fn(reinterpret_cast<PRTL_OSVERSIONINFOW>(&info)) == 0 && info.dwBuildNumber > 0) {
        outMajor = static_cast<uint32_t>(info.dwMajorVersion);
        outMinor = static_cast<uint32_t>(info.dwMinorVersion);
        outBuild = static_cast<uint32_t>(info.dwBuildNumber);
        outIsServer = (info.wProductType != VER_NT_WORKSTATION);
    }
}

bool probeTransparencyEnabled() noexcept {
    DWORD val = 1u;
    DWORD cb = sizeof(val);
    const LSTATUS st = RegGetValueW(
        HKEY_CURRENT_USER,
        kRegPersonalizeSubKey,
        kRegEnableTransparencyValue,
        RRF_RT_REG_DWORD,
        nullptr,
        &val,
        &cb);
    if (st == ERROR_SUCCESS) {
        return val != 0u;
    }
    return true;
}

bool probeHighContrastEnabled() noexcept {
    HIGHCONTRASTW hc{};
    hc.cbSize = sizeof(hc);
    if (SystemParametersInfoW(SPI_GETHIGHCONTRAST, sizeof(hc), &hc, 0) != FALSE) {
        return (hc.dwFlags & HCF_HIGHCONTRASTON) != 0u;
    }
    return false;
}

bool probeReducedMotionEnabled() noexcept {
    BOOL clientAreaAnimation = TRUE;
    if (SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &clientAreaAnimation, 0) != FALSE) {
        return clientAreaAnimation == FALSE;
    }
    return false;
}

float probeTextScaleFactor() noexcept {
    DWORD pct = 100u;
    DWORD cb = sizeof(pct);
    const LSTATUS st = RegGetValueW(
        HKEY_CURRENT_USER,
        kRegAccessibilitySubKey,
        kRegTextScaleFactorValue,
        RRF_RT_REG_DWORD,
        nullptr,
        &pct,
        &cb);
    if (st == ERROR_SUCCESS && pct > 0u) {
        return clampTextScale(static_cast<float>(pct) / kPercentDivisor);
    }
    return kDefaultTextScaleFactor;
}

void logSnapshotTransition(const RuntimeCapabilitiesSnapshot& snap, const char* reason) noexcept {
    try {
        LOG_INFO(
            "RuntimeCapabilities updated ({}): rev={}, build={}, win11={}, server={}, "
            "renderTier={}, backdropTier={}, colorTier={}, textScale={:.2f}, "
            "highContrast={}, reducedMotion={}, transparency={}, rdp={}, elevated={}, "
            "debugDirtyRects={}, chaos={}",
            reason,
            snap.revision,
            snap.osBuild,
            snap.isWin11,
            snap.isWindowsServer,
            renderTierToString(snap.renderTier),
            backdropTierToString(snap.backdropTier),
            colorTierToString(snap.colorTier),
            snap.textScaleFactor,
            snap.highContrast,
            snap.reducedMotion,
            snap.transparencyEnabled,
            snap.isRemoteSession,
            snap.isElevated,
            snap.debugDirtyRects,
            snap.chaosActive);
    } catch (...) {
    }
}

}  // namespace

RuntimeCapabilitiesSnapshot resolveRuntimeCapabilities(
    const RawRuntimeEnvironment& raw,
    const RuntimeChaosOverrides& chaos) noexcept {
    RuntimeCapabilitiesSnapshot snap{};
    snap.osMajor = raw.osMajor;
    snap.osMinor = raw.osMinor;
    snap.osBuild = raw.osBuild;
    snap.isWin11 = !chaos.simulateWin10 && (raw.osBuild >= kWin11FirstBuild);
    snap.isWin1122H2OrNewer = !chaos.simulateWin10 && (raw.osBuild >= kWin11BackdropFirstBuild);
    snap.isWindowsServer = raw.isWindowsServer;
    snap.dwmCompositionEnabled = raw.dwmCompositionEnabled;
    snap.transparencyEnabled = raw.transparencyEnabled;
    snap.highContrast = raw.highContrast || chaos.simulateHighContrast;
    snap.reducedMotion = raw.reducedMotion || raw.isRemoteSession || chaos.simulateReducedMotion;
    snap.isRemoteSession = raw.isRemoteSession;
    snap.isSoftwareAdapter = raw.isSoftwareAdapter || chaos.simulateWarp;
    snap.isElevated = raw.isElevated;
    snap.debugDirtyRects = chaos.debugDirtyRects;
    snap.chaosActive = chaos.anyActive();

    if (chaos.simulateWarp || raw.isSoftwareAdapter) {
        snap.renderTier = RenderTier::SoftwareWarp;
    } else if (raw.isRemoteSession) {
        snap.renderTier = RenderTier::HardwareReduced;
    } else {
        snap.renderTier = RenderTier::HardwareFull;
    }

    if (snap.highContrast) {
        snap.backdropTier = BackdropTier::HighContrast;
    } else if (snap.isWin1122H2OrNewer &&
               raw.dwmCompositionEnabled &&
               raw.transparencyEnabled &&
               !raw.isRemoteSession &&
               !raw.isWindowsServer) {
        snap.backdropTier = BackdropTier::Win11MicaAndAcrylic;
    } else {
        snap.backdropTier = BackdropTier::LegacySolid;
    }

    snap.colorTier = raw.isHdrActive ? ColorTier::HdrActive : ColorTier::Sdr8Bit;
    snap.textScaleFactor = clampTextScale(
        chaos.simulateTextScale.has_value() ? *chaos.simulateTextScale : raw.textScaleFactor);
    snap.revision = 0u;
    return snap;
}

RuntimeChaosOverrides parseRuntimeChaosOverrides(
    const std::function<std::optional<std::string>(const char*)>& envLookup) {
    RuntimeChaosOverrides chaos{};
    if (!envLookup) {
        return chaos;
    }
    chaos.simulateWarp = parseEnvBool(envLookup(kEnvSimulateWarp));
    chaos.simulateWin10 = parseEnvBool(envLookup(kEnvSimulateWin10));
    chaos.simulateHighContrast = parseEnvBool(envLookup(kEnvSimulateHighContrast));
    chaos.simulateReducedMotion = parseEnvBool(envLookup(kEnvSimulateReducedMotion));
    chaos.simulateTextScale = parseEnvTextScale(envLookup(kEnvSimulateTextScale));
    chaos.debugDirtyRects = parseEnvBool(envLookup(kEnvDebugDirtyRects));
    return chaos;
}

RuntimeChaosOverrides parseRuntimeChaosOverridesFromEnv() {
    return parseRuntimeChaosOverrides([](const char* key) { return readWin32EnvVar(key); });
}

RawRuntimeEnvironment probeRawRuntimeEnvironment() noexcept {
    RawRuntimeEnvironment raw{};
    probeOsVersionInfo(raw.osMajor, raw.osMinor, raw.osBuild, raw.isWindowsServer);

    BOOL dwmEnabled = FALSE;
    if (SUCCEEDED(DwmIsCompositionEnabled(&dwmEnabled))) {
        raw.dwmCompositionEnabled = (dwmEnabled != FALSE);
    }

    raw.transparencyEnabled = probeTransparencyEnabled();
    raw.highContrast = probeHighContrastEnabled();
    raw.reducedMotion = probeReducedMotionEnabled();
    raw.textScaleFactor = probeTextScaleFactor();
    raw.isRemoteSession = (GetSystemMetrics(SM_REMOTESESSION) != 0);
    // 严格遵守冷启动零重型 DLL 预载红线：此处不加载 d3d11/dxgi，
    // 硬件适配器与 HDR 状态由渲染管线初始化后通过 updateDetected* 安全回填。
    raw.isSoftwareAdapter = false;
    raw.isHdrActive = false;
    raw.isElevated = WinUtils::isCurrentProcessElevated();
    return raw;
}

struct RuntimeCapabilities::Impl {
    mutable std::mutex mutex;
    RawRuntimeEnvironment lastRaw{};
    RuntimeChaosOverrides lastChaos{};
    RuntimeCapabilitiesSnapshot currentSnapshot{};
    bool initialized = false;
    bool detectedSoftwareAdapter = false;
    bool detectedHdrActive = false;
    uint64_t revision = 0u;
    std::atomic<bool> debugDirtyRects{false};
};

RuntimeCapabilities::RuntimeCapabilities()
    : m_impl(new Impl()) {
    (void)refresh();
}

RuntimeCapabilities::~RuntimeCapabilities() {
    delete m_impl;
    m_impl = nullptr;
}

RuntimeCapabilities& RuntimeCapabilities::instance() {
    static RuntimeCapabilities inst;
    return inst;
}

RuntimeCapabilitiesSnapshot RuntimeCapabilities::snapshot() const {
    std::lock_guard<std::mutex> lock(m_impl->mutex);
    return m_impl->currentSnapshot;
}

RuntimeCapabilitiesSnapshot RuntimeCapabilities::current() {
    return instance().snapshot();
}

RuntimeCapabilitiesSnapshot RuntimeCapabilities::refresh() {
    RawRuntimeEnvironment probed = probeRawRuntimeEnvironment();
    const RuntimeChaosOverrides chaos = parseRuntimeChaosOverridesFromEnv();

    RuntimeCapabilitiesSnapshot updated{};
    bool changed = false;
    {
        std::lock_guard<std::mutex> lock(m_impl->mutex);
        probed.isSoftwareAdapter = m_impl->detectedSoftwareAdapter;
        probed.isHdrActive = m_impl->detectedHdrActive;

        RuntimeCapabilitiesSnapshot candidate = resolveRuntimeCapabilities(probed, chaos);
        if (!m_impl->initialized || !candidate.sameCapabilitiesAs(m_impl->currentSnapshot)) {
            ++m_impl->revision;
            candidate.revision = m_impl->revision;
            m_impl->currentSnapshot = candidate;
            m_impl->initialized = true;
            changed = true;
        }
        m_impl->lastRaw = probed;
        m_impl->lastChaos = chaos;
        m_impl->debugDirtyRects.store(m_impl->currentSnapshot.debugDirtyRects, std::memory_order_relaxed);
        updated = m_impl->currentSnapshot;
    }

    if (changed) {
        logSnapshotTransition(updated, "refresh");
    }
    return updated;
}

void RuntimeCapabilities::updateDetectedSoftwareAdapter(bool isSoftware) {
    RuntimeCapabilitiesSnapshot updated{};
    bool changed = false;
    {
        std::lock_guard<std::mutex> lock(m_impl->mutex);
        if (m_impl->initialized && m_impl->detectedSoftwareAdapter == isSoftware) {
            return;
        }
        m_impl->detectedSoftwareAdapter = isSoftware;
        m_impl->lastRaw.isSoftwareAdapter = isSoftware;

        RuntimeCapabilitiesSnapshot candidate = resolveRuntimeCapabilities(m_impl->lastRaw, m_impl->lastChaos);
        if (!m_impl->initialized || !candidate.sameCapabilitiesAs(m_impl->currentSnapshot)) {
            ++m_impl->revision;
            candidate.revision = m_impl->revision;
            m_impl->currentSnapshot = candidate;
            m_impl->initialized = true;
            changed = true;
        }
        m_impl->debugDirtyRects.store(m_impl->currentSnapshot.debugDirtyRects, std::memory_order_relaxed);
        updated = m_impl->currentSnapshot;
    }

    if (changed) {
        logSnapshotTransition(updated, "software_adapter");
    }
}

void RuntimeCapabilities::updateDetectedHdrActive(bool isHdr) {
    RuntimeCapabilitiesSnapshot updated{};
    bool changed = false;
    {
        std::lock_guard<std::mutex> lock(m_impl->mutex);
        if (m_impl->initialized && m_impl->detectedHdrActive == isHdr) {
            return;
        }
        m_impl->detectedHdrActive = isHdr;
        m_impl->lastRaw.isHdrActive = isHdr;

        RuntimeCapabilitiesSnapshot candidate = resolveRuntimeCapabilities(m_impl->lastRaw, m_impl->lastChaos);
        if (!m_impl->initialized || !candidate.sameCapabilitiesAs(m_impl->currentSnapshot)) {
            ++m_impl->revision;
            candidate.revision = m_impl->revision;
            m_impl->currentSnapshot = candidate;
            m_impl->initialized = true;
            changed = true;
        }
        m_impl->debugDirtyRects.store(m_impl->currentSnapshot.debugDirtyRects, std::memory_order_relaxed);
        updated = m_impl->currentSnapshot;
    }

    if (changed) {
        logSnapshotTransition(updated, "hdr_active");
    }
}

bool RuntimeCapabilities::isDebugDirtyRectsEnabled() const noexcept {
    return m_impl->debugDirtyRects.load(std::memory_order_relaxed);
}

}  // namespace tools3000::core
