#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrProbeCache.h — DirectML GPU 探针健康凭据轻量持久化缓存
//
// 核心职责:
//   1. 将已通过真实合成图自检探针的 (显卡 VendorId/DeviceId/AdapterLuid + 驱动版本
//      + 模型引擎代数/档位 + det/rec 模型文件大小与修改时间) 签名持久化至
//      <AppDataDir>/cache/ocr_gpu_probe_cache.json；
//   2. 下次独立 OCR Worker 冷启动遇到同一硬件与模型组合时直接跳过冗余探针桶预编，
//      直奔当前图片真实命中的唯一 det/rec 桶，显著削平首次 OCR 瞬态内存尖峰并砍半冷启耗时；
//   3. 一旦换卡、升驱动、换模型或推理期发生 GPU 异常黑名单拉黑，凭据自动失效或主动清零自愈。
//
// Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_OCR_OCRPROBECACHE_H
#define TOOLS3000_OCR_OCRPROBECACHE_H

#include "common/AtomicFile.h"
#include "core/utils/WinUtils.h"

#include <nlohmann/json.hpp>

#include <cstdint>
#include <filesystem>
#include <format>
#include <fstream>
#include <optional>
#include <string>
#include <string_view>

namespace tools3000::ocr {

struct OcrGpuProbeSignatureInput {
    uint32_t vendorId = 0;
    uint32_t deviceId = 0;
    uint32_t luidLow = 0;
    int32_t luidHigh = 0;
    int64_t driverVersionQuad = 0;
    uint64_t dedicatedVramBytes = 0;
    std::string engineGeneration;
    std::string modelTier;
    uint64_t detFileBytes = 0;
    int64_t detMtimeTicks = 0;
    uint64_t recFileBytes = 0;
    int64_t recMtimeTicks = 0;
};

struct OcrGpuProbeCacheRecord {
    std::string signature;
    bool supportsBatchEval = true;
    bool preferCpu = false;
    int64_t gpuProbeMs = 0;
    int64_t cpuProbeMs = 0;
    std::string demotionReason;
};

class OcrProbeCache final {
public:
    static constexpr int kSchemaVersion = 1;

    static std::filesystem::path defaultCachePath() {
        return tools3000::core::WinUtils::getAppDataDirectory() / L"cache" / L"ocr_gpu_probe_cache.json";
    }

    static std::pair<uint64_t, int64_t> queryFileStamp(const std::filesystem::path& filePath) noexcept {
        std::error_code ec;
        const auto sz = std::filesystem::file_size(filePath, ec);
        if (ec) return {0u, 0};
        const auto mtime = std::filesystem::last_write_time(filePath, ec);
        if (ec) return {static_cast<uint64_t>(sz), 0};
        return {static_cast<uint64_t>(sz), static_cast<int64_t>(mtime.time_since_epoch().count())};
    }

    static std::string buildSignature(const OcrGpuProbeSignatureInput& in) {
        return std::format(
            "v{}|{:04X}:{:04X}|{:X}:{:X}|drv={:X}|vram={}|gen={}|tier={}|det={}:{}|rec={}:{}",
            kSchemaVersion,
            in.vendorId,
            in.deviceId,
            in.luidHigh,
            in.luidLow,
            static_cast<uint64_t>(in.driverVersionQuad),
            in.dedicatedVramBytes,
            in.engineGeneration,
            in.modelTier,
            in.detFileBytes,
            in.detMtimeTicks,
            in.recFileBytes,
            in.recMtimeTicks);
    }

    static std::optional<OcrGpuProbeCacheRecord> loadIfMatches(
        const std::string& expectedSignature,
        const std::filesystem::path& cachePath = defaultCachePath()) noexcept {
        if (expectedSignature.empty() || cachePath.empty()) return std::nullopt;
        try {
            std::error_code ec;
            if (!std::filesystem::is_regular_file(cachePath, ec) || ec) return std::nullopt;
            const auto sz = std::filesystem::file_size(cachePath, ec);
            if (ec || sz == 0 || sz > 64u * 1024u) return std::nullopt;

            std::ifstream ifs(cachePath, std::ios::binary);
            if (!ifs) return std::nullopt;
            const nlohmann::json doc = nlohmann::json::parse(ifs, nullptr, false);
            if (!doc.is_object()) return std::nullopt;
            if (doc.value("version", 0) != kSchemaVersion) return std::nullopt;
            const std::string sig = doc.value("signature", std::string{});
            if (sig != expectedSignature) return std::nullopt;

            OcrGpuProbeCacheRecord rec{};
            rec.signature = sig;
            rec.supportsBatchEval = doc.value("supportsBatchEval", true);
            rec.preferCpu = doc.value("preferCpu", false);
            rec.gpuProbeMs = doc.value("gpuProbeMs", int64_t{0});
            rec.cpuProbeMs = doc.value("cpuProbeMs", int64_t{0});
            rec.demotionReason = doc.value("demotionReason", std::string{});
            return rec;
        } catch (...) {
            return std::nullopt;
        }
    }

    static bool save(
        const OcrGpuProbeCacheRecord& rec,
        const std::filesystem::path& cachePath = defaultCachePath()) noexcept {
        if (rec.signature.empty() || cachePath.empty()) return false;
        try {
            std::error_code ec;
            if (!cachePath.parent_path().empty()) {
                std::filesystem::create_directories(cachePath.parent_path(), ec);
            }
            const nlohmann::json doc = {
                {"version", kSchemaVersion},
                {"signature", rec.signature},
                {"supportsBatchEval", rec.supportsBatchEval},
                {"preferCpu", rec.preferCpu},
                {"gpuProbeMs", rec.gpuProbeMs},
                {"cpuProbeMs", rec.cpuProbeMs},
                {"demotionReason", rec.demotionReason},
            };
            const std::string body = doc.dump();
            return tools3000::common::atomicWriteBinaryFileWithFlush(
                cachePath.wstring(), body.data(), body.size(), /*flushToDisk=*/false);
        } catch (...) {
            return false;
        }
    }

    /// 基于当前硬件与模型指纹持久化慢 GPU 自动淘汰决定（preferCpu=true）
    static bool savePreferCpuDecision(
        const std::string& signature,
        int64_t gpuProbeMs,
        int64_t cpuProbeMs,
        std::string_view demotionReason,
        const std::filesystem::path& cachePath = defaultCachePath()) noexcept {
        if (signature.empty()) return false;
        OcrGpuProbeCacheRecord rec{};
        rec.signature = signature;
        rec.supportsBatchEval = false;
        rec.preferCpu = true;
        rec.gpuProbeMs = gpuProbeMs;
        rec.cpuProbeMs = cpuProbeMs;
        rec.demotionReason = std::string(demotionReason);
        return save(rec, cachePath);
    }

    /// 宿主侧兜底：若本地已有有效探针缓存记录，保留其精确硬件指纹并将 preferCpu 置为 true
    static bool markExistingAsPreferCpu(
        int64_t gpuProbeMs,
        std::string_view demotionReason,
        const std::filesystem::path& cachePath = defaultCachePath()) noexcept {
        if (cachePath.empty()) return false;
        try {
            std::error_code ec;
            if (!std::filesystem::is_regular_file(cachePath, ec) || ec) return false;
            const auto sz = std::filesystem::file_size(cachePath, ec);
            if (ec || sz == 0 || sz > 64u * 1024u) return false;
            nlohmann::json doc;
            {
                std::ifstream ifs(cachePath, std::ios::binary);
                if (!ifs) return false;
                doc = nlohmann::json::parse(ifs, nullptr, false);
            }
            if (!doc.is_object() || doc.value("version", 0) != kSchemaVersion) return false;
            const std::string sig = doc.value("signature", std::string{});
            if (sig.empty()) return false;
            const int64_t prevCpuMs = doc.value("cpuProbeMs", int64_t{0});
            return savePreferCpuDecision(sig, gpuProbeMs, prevCpuMs, demotionReason, cachePath);
        } catch (...) {
            return false;
        }
    }

    /// 轻量只读查询：当前缓存文件是否记录了慢 GPU 自动淘汰标记（供设置页状态展示）
    static bool isPreferCpuCached(
        const std::filesystem::path& cachePath = defaultCachePath()) noexcept {
        if (cachePath.empty()) return false;
        try {
            std::error_code ec;
            if (!std::filesystem::is_regular_file(cachePath, ec) || ec) return false;
            const auto sz = std::filesystem::file_size(cachePath, ec);
            if (ec || sz == 0 || sz > 64u * 1024u) return false;
            std::ifstream ifs(cachePath, std::ios::binary);
            if (!ifs) return false;
            const nlohmann::json doc = nlohmann::json::parse(ifs, nullptr, false);
            if (!doc.is_object() || doc.value("version", 0) != kSchemaVersion) return false;
            return doc.value("preferCpu", false);
        } catch (...) {
            return false;
        }
    }

    static void invalidate(const std::filesystem::path& cachePath = defaultCachePath()) noexcept {
        if (cachePath.empty()) return;
        std::error_code ec;
        std::filesystem::remove(cachePath, ec);
    }
};

}  // namespace tools3000::ocr

#endif  // TOOLS3000_OCR_OCRPROBECACHE_H
