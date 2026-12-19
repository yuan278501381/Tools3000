#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// RecordEncoderPolicy.h — 录屏硬件/软件编码器单一事实源策略、厂商剪枝与持久化熔断缓存 (SSOT)
//
// 职责：
//   1. 统一 RecordEncodeWorker 与 ScreenRecorder 进程内候选列表，彻底消除格式分裂与静默降级；
//   2. 基于 DXGI 主显卡 VendorId 剪枝无关厂商专有编码器（AMD 跳过 nvenc/qsv，杜绝无效探测）；
//   3. 持久化单候选超时/崩溃熔断缓存（键含显卡、驱动版本与 OS Build，驱动升级自动失效重探）；
//   4. 提供共享单调截止时间计算、编码模式枚举（auto/hardware/software）与格式降级判定纯函数。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_RECORDENCODERPOLICY_H
#define TOOLS3000_CAPTURE_RECORDENCODERPOLICY_H

#include "capture/ScreenRecorder.h"
#include "core/config/ConfigManager.h"
#include "core/logger/Logger.h"

#include <nlohmann/json.hpp>

#include <windows.h>
#include <dxgi.h>
#pragma comment(lib, "dxgi.lib")

#include <algorithm>
#include <array>
#include <chrono>
#include <cstdint>
#include <cstring>
#include <ctime>
#include <filesystem>
#include <fstream>
#include <mutex>
#include <sstream>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::capture {

enum class RecordEncoderMode : int {
    Auto = 0,
    HardwareOnly = 1,
    SoftwareOnly = 2,
};

enum class GpuVendor : uint32_t {
    Unknown = 0,
    Nvidia  = 0x10DEu,
    Intel   = 0x8086u,
    Amd     = 0x1002u,
};

inline RecordEncoderMode parseRecordEncoderMode(std::string_view text) noexcept {
    if (text == "hardware" || text == "hw") return RecordEncoderMode::HardwareOnly;
    if (text == "software" || text == "sw") return RecordEncoderMode::SoftwareOnly;
    return RecordEncoderMode::Auto;
}

inline const char* recordEncoderModeToString(RecordEncoderMode mode) noexcept {
    switch (mode) {
        case RecordEncoderMode::HardwareOnly: return "hardware";
        case RecordEncoderMode::SoftwareOnly: return "software";
        case RecordEncoderMode::Auto:
        default:                              return "auto";
    }
}

inline bool isHardwareEncoderCodecName(std::string_view name) noexcept {
    return name.find("_nvenc") != std::string_view::npos ||
           name.find("_qsv")   != std::string_view::npos ||
           name.find("_amf")   != std::string_view::npos ||
           name.find("_mf")    != std::string_view::npos;
}

inline bool isVendorSpecificMismatch(std::string_view codecName, GpuVendor primaryVendor) noexcept {
    if (primaryVendor == GpuVendor::Unknown) return false;
    if (codecName.find("_nvenc") != std::string_view::npos && primaryVendor != GpuVendor::Nvidia) return true;
    if (codecName.find("_qsv")   != std::string_view::npos && primaryVendor != GpuVendor::Intel)  return true;
    if (codecName.find("_amf")   != std::string_view::npos && primaryVendor != GpuVendor::Amd)    return true;
    return false;
}

/// 判定实际选中编码器是否相对于用户请求的录制格式发生了降级（如请求 H.265 实际落回 H.264/mpeg4）
inline bool isCodecFormatDowngraded(RecordFormat requested, std::string_view chosenCodecName) noexcept {
    if (chosenCodecName.empty()) return false;
    if (requested == RecordFormat::MP4_H265) {
        return chosenCodecName.find("hevc") == std::string_view::npos &&
               chosenCodecName.find("x265") == std::string_view::npos;
    }
    if (requested == RecordFormat::MP4_H264) {
        // 2K/4K 下 hevc_mf 属于主动提质，不算降级；仅 mpeg4 等旧编码器算降级
        return chosenCodecName == "mpeg4";
    }
    return false;
}

inline std::vector<std::string> splitCsvTokens(std::string_view csv) {
    std::vector<std::string> out;
    size_t start = 0;
    while (start <= csv.size()) {
        const size_t comma = csv.find(',', start);
        const std::string_view tok = (comma == std::string_view::npos)
            ? csv.substr(start)
            : csv.substr(start, comma - start);
        if (!tok.empty()) out.emplace_back(tok);
        if (comma == std::string_view::npos) break;
        start = comma + 1;
    }
    return out;
}

inline std::string joinCsvTokens(const std::vector<std::string>& items) {
    std::string out;
    for (size_t i = 0; i < items.size(); ++i) {
        if (i > 0) out.push_back(',');
        out += items[i];
    }
    return out;
}

/// 共享单调截止时间：确保多段 IPC 读操作总耗时严格不超过单个初始化预算
inline DWORD remainingDeadlineMs(
    std::chrono::steady_clock::time_point deadline,
    DWORD minFloorMs = 1u) noexcept {
    const auto now = std::chrono::steady_clock::now();
    if (now >= deadline) return minFloorMs;
    const auto ms = std::chrono::duration_cast<std::chrono::milliseconds>(deadline - now).count();
    return ms > 0 ? static_cast<DWORD>(ms) : minFloorMs;
}

/// 单一事实源候选编码器列表生成器（同时驱动 RecordEncodeWorker 与 ScreenRecorder）
inline std::vector<std::string> buildOrderedEncoderCandidateNames(
    RecordFormat format,
    int width,
    int height,
    RecordEncoderMode mode,
    GpuVendor vendor,
    const std::vector<std::string>& blockedCodecs) {
    std::vector<std::string> out;
    auto isBlocked = [&](std::string_view name) {
        return std::find(blockedCodecs.begin(), blockedCodecs.end(), name) != blockedCodecs.end();
    };
    auto pushIfAllowed = [&](std::string_view name) {
        if (name.empty()) return;
        const bool isHw = isHardwareEncoderCodecName(name);
        if (mode == RecordEncoderMode::SoftwareOnly && isHw) return;
        if (mode == RecordEncoderMode::HardwareOnly && !isHw) return;
        if (isHw && isVendorSpecificMismatch(name, vendor)) return;
        if (isHw && isBlocked(name)) return;
        if (std::find(out.begin(), out.end(), name) == out.end()) {
            out.emplace_back(name);
        }
    };

    const int64_t area = static_cast<int64_t>((std::max)(0, width)) * static_cast<int64_t>((std::max)(0, height));
    if (format == RecordFormat::MP4_H264) {
        for (const char* name : {"h264_nvenc", "h264_qsv", "h264_amf", "h264_mf"}) {
            pushIfAllowed(name);
        }
        if (area > (1920LL * 1200LL)) {
            pushIfAllowed("hevc_mf");
        }
        for (const char* name : {"libx264", "libopenh264", "mpeg4"}) {
            pushIfAllowed(name);
        }
    } else if (format == RecordFormat::MP4_H265) {
        for (const char* name : {"hevc_nvenc", "hevc_qsv", "hevc_amf", "hevc_mf",
                                 "libx265", "libx264", "mpeg4"}) {
            pushIfAllowed(name);
        }
    } else if (format == RecordFormat::WebM_VP9) {
        pushIfAllowed("libvpx-vp9");
    }
    return out;
}

inline int64_t currentUnixEpochSeconds() noexcept {
    return static_cast<int64_t>(std::chrono::duration_cast<std::chrono::seconds>(
        std::chrono::system_clock::now().time_since_epoch()).count());
}

inline std::string buildWindowsOsBuildTag() {
    using RtlGetVersionFn = LONG(WINAPI*)(OSVERSIONINFOEXW*);
    OSVERSIONINFOEXW osvi{};
    osvi.dwOSVersionInfoSize = sizeof(osvi);
    if (HMODULE ntdll = GetModuleHandleW(L"ntdll.dll")) {
        if (auto fn = reinterpret_cast<RtlGetVersionFn>(GetProcAddress(ntdll, "RtlGetVersion"))) {
            if (fn(&osvi) == 0) {
                return std::to_string(osvi.dwBuildNumber);
            }
        }
    }
    return "0";
}

/// 通过 DXGI 读取主显卡 VendorId/DeviceId 与驱动指纹（<2ms，零 D3D11 设备创建开销）
struct GpuProbeIdentity {
    GpuVendor vendor = GpuVendor::Unknown;
    std::string envKey = "unknown";
};

inline GpuProbeIdentity detectPrimaryGpuIdentity() {
    static std::mutex s_mutex;
    static bool s_cached = false;
    static GpuProbeIdentity s_id{};
    std::lock_guard<std::mutex> lock(s_mutex);
    if (s_cached) return s_id;

    GpuProbeIdentity id{};
    const std::string osBuild = buildWindowsOsBuildTag();
    IDXGIFactory1* factory = nullptr;
    if (SUCCEEDED(CreateDXGIFactory1(__uuidof(IDXGIFactory1), reinterpret_cast<void**>(&factory))) && factory) {
        IDXGIAdapter1* adapter = nullptr;
        if (SUCCEEDED(factory->EnumAdapters1(0, &adapter)) && adapter) {
            DXGI_ADAPTER_DESC1 desc{};
            if (SUCCEEDED(adapter->GetDesc1(&desc))) {
                if (desc.VendorId == static_cast<UINT>(GpuVendor::Nvidia)) id.vendor = GpuVendor::Nvidia;
                else if (desc.VendorId == static_cast<UINT>(GpuVendor::Intel)) id.vendor = GpuVendor::Intel;
                else if (desc.VendorId == static_cast<UINT>(GpuVendor::Amd)) id.vendor = GpuVendor::Amd;

                LARGE_INTEGER umd{};
                uint64_t drvVer = 0;
                if (SUCCEEDED(adapter->CheckInterfaceSupport(__uuidof(IDXGIDevice), &umd))) {
                    drvVer = static_cast<uint64_t>(umd.QuadPart);
                }
                std::ostringstream oss;
                oss << "v" << std::hex << desc.VendorId
                    << "_d" << desc.DeviceId
                    << "_drv" << drvVer
                    << "_os" << std::dec << osBuild;
                id.envKey = oss.str();
            }
            adapter->Release();
        }
        factory->Release();
    }
    if (id.envKey.empty() || id.envKey == "unknown") {
        id.envKey = "generic_os" + osBuild;
    }
    s_id = id;
    s_cached = true;
    return s_id;
}

/// 跨进程/跨会话持久化编码器探测结果与单候选熔断器
class RecordEncoderProbeCache {
public:
    static constexpr int64_t kBlockTtlSeconds = 7LL * 24LL * 3600LL; // 7 天后或驱动升级后自动重探

    static RecordEncoderProbeCache& instance() {
        static RecordEncoderProbeCache inst;
        return inst;
    }

    static std::filesystem::path defaultCachePath() {
        const auto cfgPath = tools3000::core::ConfigManager::instance().configFilePath();
        if (!cfgPath.empty()) {
            return std::filesystem::path(cfgPath).parent_path() / L"record_encoder_cache.json";
        }
        wchar_t localAppData[MAX_PATH]{};
        const DWORD len = GetEnvironmentVariableW(L"LOCALAPPDATA", localAppData, MAX_PATH);
        if (len > 0 && len < MAX_PATH) {
            return std::filesystem::path(localAppData) / L"Tools3000" / L"config" / L"record_encoder_cache.json";
        }
        return {};
    }

    void setPathForTest(std::filesystem::path customPath) {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_customPath = std::move(customPath);
        m_loaded = false;
        m_doc = nlohmann::json::object();
    }

    std::vector<std::string> getBlockedCodecs(
        std::string_view envKey,
        int64_t nowEpochSec = currentUnixEpochSeconds()) {
        std::lock_guard<std::mutex> lock(m_mutex);
        ensureLoadedLocked();
        std::vector<std::string> blocked;
        const std::string ek(envKey);
        if (!m_doc.contains("blocked") || !m_doc["blocked"].is_object()) return blocked;
        const auto& blockedObj = m_doc["blocked"];
        if (!blockedObj.contains(ek) || !blockedObj[ek].is_object()) return blocked;
        for (const auto& [codecName, meta] : blockedObj[ek].items()) {
            if (!meta.is_object()) continue;
            const int64_t until = meta.value("until", int64_t{0});
            if (until > nowEpochSec) {
                blocked.push_back(codecName);
            }
        }
        std::sort(blocked.begin(), blocked.end());
        return blocked;
    }

    void recordCodecTimeoutOrHang(
        std::string_view envKey,
        std::string_view codecName,
        std::string_view reason,
        int64_t nowEpochSec = currentUnixEpochSeconds()) {
        if (envKey.empty() || codecName.empty() || !isHardwareEncoderCodecName(codecName)) return;
        std::lock_guard<std::mutex> lock(m_mutex);
        ensureLoadedLocked();
        m_doc["version"] = 1;
        auto& entry = m_doc["blocked"][std::string(envKey)][std::string(codecName)];
        entry = {
            {"until", nowEpochSec + kBlockTtlSeconds},
            {"recordedAt", nowEpochSec},
            {"reason", std::string(reason)}
        };
        saveAtomicLocked();
        LOG_WARN("RecordEncoderProbeCache: circuit-broke codec={} for env={} (reason={}, ttl=7d)",
                 codecName, envKey, reason);
    }

    void recordCodecSuccess(
        std::string_view envKey,
        RecordFormat format,
        std::string_view codecName,
        int64_t nowEpochSec = currentUnixEpochSeconds()) {
        if (envKey.empty() || codecName.empty()) return;
        std::lock_guard<std::mutex> lock(m_mutex);
        ensureLoadedLocked();
        const std::string ek(envKey);
        const std::string fk = std::to_string(static_cast<int>(format));
        bool dirty = false;
        if (m_doc.contains("blocked") && m_doc["blocked"].is_object() &&
            m_doc["blocked"].contains(ek) && m_doc["blocked"][ek].is_object()) {
            if (m_doc["blocked"][ek].erase(std::string(codecName)) > 0) {
                dirty = true;
            }
        }
        auto& prev = m_doc["preferred"][ek][fk];
        if (!prev.is_object() || prev.value("codec", std::string{}) != codecName) {
            m_doc["version"] = 1;
            prev = {{"codec", std::string(codecName)}, {"updatedAt", nowEpochSec}};
            dirty = true;
        }
        if (dirty) {
            saveAtomicLocked();
        }
    }

    void clearAll() {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_doc = nlohmann::json{{"version", 1}, {"blocked", nlohmann::json::object()}, {"preferred", nlohmann::json::object()}};
        m_loaded = true;
        saveAtomicLocked();
        LOG_INFO("RecordEncoderProbeCache: cleared all cached encoder blocks and preferences");
    }

private:
    std::filesystem::path resolvedPathLocked() const {
        return m_customPath.empty() ? defaultCachePath() : m_customPath;
    }

    void ensureLoadedLocked() {
        if (m_loaded) return;
        m_loaded = true;
        m_doc = nlohmann::json{{"version", 1}, {"blocked", nlohmann::json::object()}, {"preferred", nlohmann::json::object()}};
        const auto p = resolvedPathLocked();
        std::error_code ec;
        if (p.empty() || !std::filesystem::is_regular_file(p, ec)) return;
        std::ifstream ifs(p, std::ios::binary);
        if (!ifs.is_open()) return;
        try {
            const auto parsed = nlohmann::json::parse(ifs);
            if (parsed.is_object()) m_doc = parsed;
        } catch (...) {
        }
    }

    void saveAtomicLocked() const {
        const auto p = resolvedPathLocked();
        if (p.empty()) return;
        std::error_code ec;
        if (p.has_parent_path()) {
            std::filesystem::create_directories(p.parent_path(), ec);
        }
        const std::filesystem::path tmp = p.wstring() + L".tmp." + std::to_wstring(GetCurrentProcessId());
        {
            std::ofstream ofs(tmp, std::ios::binary | std::ios::trunc);
            if (!ofs.is_open()) return;
            const std::string payload = m_doc.dump(2) + "\n";
            ofs.write(payload.data(), static_cast<std::streamsize>(payload.size()));
            ofs.flush();
            if (!ofs.good()) return;
        }
        MoveFileExW(tmp.c_str(), p.c_str(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH);
    }

    std::mutex m_mutex;
    std::filesystem::path m_customPath;
    bool m_loaded = false;
    nlohmann::json m_doc = nlohmann::json::object();
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_RECORDENCODERPOLICY_H
