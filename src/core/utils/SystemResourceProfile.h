#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SystemResourceProfile.h — 跨配置硬件分层自适应内存与 I/O 治理中枢 (SSOT)
//
// 覆盖矩阵:
//   - 操作系统: Windows 10 (Build < 22000) / Windows 11 (Build >= 22000) / Server / RDP
//   - 物理内存: <=8GB (受限型) / 12~24GB (均衡型) / >=32GB (高配工作站型)
//   - 存储介质: SSD / NVMe vs 机械硬盘 (HDD, SeekPenalty / 非 TRIM)
//   - 显卡形态: 无硬件 GPU (虚拟机/WARP) / 集成核显 (共享内存) / 独立显卡 (>=1.5GB 独显)
//
// 原则:
//   1. 全部策略计算为无状态纯函数，便于单元测试对全部硬件组合矩阵执行确定性边界验证；
//   2. 真实主机画像仅在首次访问时探测一次并缓存（0 热路径系统调用/磁盘 I/O 开销）；
//   3. 严格做到 0 功能阉割、0 跨模块连坐，所有数值均按硬件物理约束平滑分层。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_SYSTEM_RESOURCE_PROFILE_H
#define TOOLS3000_CORE_UTILS_SYSTEM_RESOURCE_PROFILE_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "core/utils/WinUtils.h"

#include <windows.h>
#include <dxgi1_2.h>
#include <wrl/client.h>

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <filesystem>
#include <mutex>
#include <string_view>

namespace tools3000::core {

/// 主机物理内存分层
enum class MemoryTier : uint8_t {
    Constrained  = 0,  ///< <= 10 GiB (覆盖 4GB / 8GB 内存设备)
    Balanced     = 1,  ///< 10 GiB < RAM < 28 GiB (覆盖 12GB / 16GB / 24GB 主力设备)
    HighCapacity = 2   ///< >= 28 GiB (覆盖 32GB / 64GB / 128GB+ 高配工作站)
};

/// 显卡计算能力分层（用于 AI 修复等 DirectML 推理任务安全选路）
enum class GpuAdapterClass : uint8_t {
    NoneOrSoftware = 0,  ///< 虚拟机 / 无物理 GPU / 仅 Microsoft Basic Render Driver (WARP) / RDP
    Integrated     = 1,  ///< 集显 / 核显 (Intel UHD/Iris Xe / AMD Radeon 共享内存，< 1.5GB 独立显存)
    Discrete       = 2   ///< 独立显卡 (>= 1.5GB 专用显存，NVIDIA / AMD / Intel Arc)
};

/// 主机硬件环境只读快照
struct HostHardwareSnapshot {
    uint64_t totalPhysMemoryBytes = 16ULL * 1024ULL * 1024ULL * 1024ULL;
    uint32_t osBuildNumber = 22000;        ///< Windows Build 号 (< 22000 为 Win10/Server2019；>= 22000 为 Win11)
    bool systemDriveRotational = false;    ///< 系统盘/数据盘是否为机械硬盘 (HDD)
    bool isRemoteSession = false;          ///< 是否运行于 RDP 远程桌面会话
    GpuAdapterClass gpuClass = GpuAdapterClass::Integrated;
    uint64_t bestDedicatedVramBytes = 0;   ///< 最强物理硬件适配器的专用显存字节数
};

/// 原生轻量弹窗（如 Slint 剪贴板、未来 Slint 搜索面板等读盘型弹窗）的错峰预热档位
enum class DiskAwarePrewarmMode : uint8_t {
    None = 0,                    ///< 8GB 受限内存 + SSD：开机 0 预载，守住极限低待机内存底线
    OsCachePrefetchOnly = 1,     ///< <=10GB 受限内存 + HDD：开机空闲仅顺序预读进 OS 页缓存（0 进程私有内存增耗）
    PrefetchAndWarmRuntime = 2   ///< >=12GB 均衡/高配：开机空闲顺序预读 + 静默预热轻量运行时与字体缓存
};

/// 跨模块通用读盘型原生弹窗分级治理策略（SSOT 纯值对象，供剪贴板、搜索面板等原生弹窗复用）
struct DiskAwarePopupPolicy {
    MemoryTier memoryTier = MemoryTier::Balanced;
    DiskAwarePrewarmMode prewarmMode = DiskAwarePrewarmMode::PrefetchAndWarmRuntime;
    bool effectiveRotationalStorage = false;  ///< 系统盘、程序安装盘 (exeDir) 或数据盘 (dataDir) 任一命中 HDD
    bool isWin10LegacyChrome = false;         ///< OS Build < 22000（Win10 / Server 走 SetWindowRgn 实时同步路径）
    bool useBackgroundIoForPrefetch = true;   ///< 非交互预读/后台扫描强制使用 THREAD_MODE_BACKGROUND_BEGIN

    uint32_t prewarmDelayMs = 12'000u;        ///< 开机错峰预热延迟（SSD 12s / HDD 30s，严格避开开机磁盘高峰）
    uint32_t previewTrimIdleMs = 25'000u;     ///< 隐藏后仅清重型 4K 预览大图延迟（秒级归还 10~20MB）
    uint32_t thumbTrimIdleMs = 600'000u;      ///< 隐藏后收缩轻量缩略图缓存延迟（HDD 延长防反复随机寻道）
    uint32_t maxThumbEntries = 72u;           ///< 缩略图 LRU 容量上限
    uint32_t keepHotThumbsOnTrim = 16u;       ///< 闲置收缩缩略图时仍保留的热点首屏张数
    uint32_t windowPurgeIdleMs = 1'200'000u;  ///< 轻窗口壳销毁延迟（0 表示常规闲置不主动销毁，仅低内存通知才销毁防 HDD 硬缺页）
    bool trimWorkingSetOnPurge = true;        ///< 销毁窗口壳时是否允许修剪工作集（HDD 严禁设为 true）
    uint32_t appMetaBatchLimit = 24u;         ///< 后台单批提取未缓存 .exe 图标数量上限（HDD 限流防抖动）
};

/// AI 智能消除 (MI-GAN 512) 推理硬件执行计划
struct InpaintExecutionPlan {
    bool useDirectMlGpu = false;           ///< true=独占 D3D11 DirectML GPU；false=纯 CPU 安全模式
    int maxInferSide = 256;                ///< 推理张量最大边长 (512 独显 / 384 Win11 大内存集显 / 256 CPU与低配)
    uint64_t idleUnloadTimeoutMs = 90000;  ///< 模型闲置自动卸载释放超时
};

/// 跨模块统一自适应资源预算
struct AdaptiveResourceBudgets {
    MemoryTier memoryTier = MemoryTier::Balanced;

    // 1. 桌面贴图热像素池与 OCR 预热治理
    uint64_t pinHotPixelBudgetBytes = 224ULL * 1024ULL * 1024ULL;
    uint64_t pinWarmCompressIdleMs = 30'000ULL;
    uint64_t pinAutoWarmupMaxPixels = 3'800'000ULL;
    size_t pinAutoWarmupMaxActivePins = 6u;

    // 2. 截图历史内存预算（仅约束无磁盘文件背书的纯内存 PNG 缓存）
    size_t captureHistoryMaxMemoryBytes = 32ULL * 1024ULL * 1024ULL;

    // 3. 智能消除后台 AI 精修临时 LRU 缓存预算（截图结束即清零）
    size_t inpaintCacheMaxBytes = 20ULL * 1024ULL * 1024ULL;
    size_t inpaintCacheMaxEntries = 24u;

    // 4. AI 修复引擎执行计划与闲置卸载
    InpaintExecutionPlan inpaintPlan{};

    // 5. OCR 独立子进程闲置退场周期
    int ocrWorkerIdleSeconds = 180;

    // 6. 主进程静默工作集水位守卫（兼顾 8GB 控内存与 HDD 防页面文件颠簸）
    uint64_t idleTrimCooldownMs = 60'000ULL;
    size_t idlePrivateWsWatermarkBytes = 14ULL * 1024ULL * 1024ULL;
    size_t idleTotalWsWatermarkBytes = 24ULL * 1024ULL * 1024ULL;
    uint32_t idleComUnloadGraceMs = 10'000u;

    // 7. 原生 GPUI 宿主与 D3D11/DComp 浮层跨配置分级生命周期预算
    //    结合线上真实用户分布 (<=8GB 8.3% / 16GB 31.9% / 32GB+ 59.8%, HDD/混合盘 26.4%, Win10/Server 29.9%)：
    //    按内存档位与磁盘介质分级保活与回收。
    uint32_t searchIdleDestroyMs = 600'000u;
    uint32_t trayIdleDestroyMs = 180'000u;
    uint32_t clipboardIdleDestroyMs = 300'000u;
    uint32_t overlayCompositorIdleReleaseMs = 25'000u;
    uint32_t statsSaveIntervalMs = 180'000u;
    bool reducedGpuEffects = false;
};

namespace resource_profile_detail {

inline constexpr uint64_t kGiB = 1024ULL * 1024ULL * 1024ULL;
inline constexpr uint64_t kMiB = 1024ULL * 1024ULL;
inline constexpr uint64_t kDiscreteVramThresholdBytes = 1536ULL * kMiB;  // 1.5 GiB
inline constexpr uint32_t kWin11FirstBuild = 22000u;

inline uint32_t queryWindowsBuildNumber() noexcept {
    using RtlGetVersionFn = LONG(WINAPI*)(PRTL_OSVERSIONINFOW);
    if (HMODULE hNtdll = GetModuleHandleW(L"ntdll.dll")) {
        auto fn = reinterpret_cast<RtlGetVersionFn>(GetProcAddress(hNtdll, "RtlGetVersion"));
        if (fn) {
            RTL_OSVERSIONINFOW info{};
            info.dwOSVersionInfoSize = sizeof(info);
            if (fn(&info) == 0 && info.dwBuildNumber > 0) {
                return static_cast<uint32_t>(info.dwBuildNumber);
            }
        }
    }
    return kWin11FirstBuild;
}

inline void probeBestGpuAdapter(GpuAdapterClass& outClass, uint64_t& outDedicatedVram) noexcept {
    outClass = GpuAdapterClass::NoneOrSoftware;
    outDedicatedVram = 0;

    // 延迟按需解析 dxgi.dll，避免在纯 CPU / 冷启动场景提前拉起图形子系统 DLL；
    // 一旦加载后不再于进程运行期主动 FreeLibrary 卸载系统图形 DLL，防止触发 Windows Server / RDP 下 DXGI 全局兼容锁状态异常。
    using CreateDxgiFactory1Fn = HRESULT(WINAPI*)(REFIID, void**);
    HMODULE hDxgi = GetModuleHandleW(L"dxgi.dll");
    if (!hDxgi) {
        hDxgi = LoadLibraryW(L"dxgi.dll");
    }
    if (!hDxgi) {
        return;
    }
    auto createFactoryFn = reinterpret_cast<CreateDxgiFactory1Fn>(GetProcAddress(hDxgi, "CreateDXGIFactory1"));
    if (!createFactoryFn) {
        return;
    }

    Microsoft::WRL::ComPtr<IDXGIFactory1> factory;
    if (FAILED(createFactoryFn(IID_PPV_ARGS(factory.GetAddressOf()))) || !factory) {
        return;
    }

    bool foundHardware = false;
    uint64_t maxDedicated = 0;
    for (UINT i = 0;; ++i) {
        Microsoft::WRL::ComPtr<IDXGIAdapter1> adapter;
        if (FAILED(factory->EnumAdapters1(i, adapter.GetAddressOf())) || !adapter) {
            break;
        }
        DXGI_ADAPTER_DESC1 desc{};
        if (FAILED(adapter->GetDesc1(&desc))) {
            continue;
        }
        // 跳过软件渲染器与 Microsoft Basic Render Driver (WARP, VendorId=0x1414)
        if ((desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0 || desc.VendorId == 0x1414u) {
            continue;
        }
        foundHardware = true;
        const uint64_t vram = static_cast<uint64_t>(desc.DedicatedVideoMemory);
        if (vram > maxDedicated) {
            maxDedicated = vram;
        }
    }

    factory.Reset();

    if (!foundHardware) {
        outClass = GpuAdapterClass::NoneOrSoftware;
        outDedicatedVram = 0;
    } else if (maxDedicated >= kDiscreteVramThresholdBytes) {
        outClass = GpuAdapterClass::Discrete;
        outDedicatedVram = maxDedicated;
    } else {
        outClass = GpuAdapterClass::Integrated;
        outDedicatedVram = maxDedicated;
    }
}

}  // namespace resource_profile_detail

/// 纯函数：根据物理内存总字节数划分内存等级
[[nodiscard]] inline constexpr MemoryTier classifyMemoryTier(uint64_t totalPhysMemoryBytes) noexcept {
    if (totalPhysMemoryBytes == 0) {
        return MemoryTier::Balanced;
    }
    if (totalPhysMemoryBytes <= 10ULL * resource_profile_detail::kGiB) {
        return MemoryTier::Constrained;
    }
    if (totalPhysMemoryBytes >= 28ULL * resource_profile_detail::kGiB) {
        return MemoryTier::HighCapacity;
    }
    return MemoryTier::Balanced;
}

/// 纯函数：计算 MI-GAN 512 AI 修复推理的硬件安全路由（全面区别独显 / Win11大内存集显 / Win10或8GB集显 / 无GPU虚拟机）
[[nodiscard]] inline constexpr InpaintExecutionPlan resolveInpaintExecutionPlan(
    const HostHardwareSnapshot& hw) noexcept {
    const MemoryTier tier = classifyMemoryTier(hw.totalPhysMemoryBytes);
    const bool isWin11OrNewer = (hw.osBuildNumber >= resource_profile_detail::kWin11FirstBuild);

    InpaintExecutionPlan plan{};
    // 1. 闲置卸载时长：低内存快退，大内存保持温热，机械硬盘延长 +30s 减少 27MB ONNX 反复冷读
    uint64_t baseUnloadMs = (tier == MemoryTier::Constrained)
        ? 45'000ULL
        : ((tier == MemoryTier::HighCapacity) ? 150'000ULL : 90'000ULL);
    if (hw.systemDriveRotational) {
        baseUnloadMs += 30'000ULL;
    }
    plan.idleUnloadTimeoutMs = baseUnloadMs;

    // 2. 虚拟机 / 无物理 GPU / RDP 会话：禁止走 DirectML-over-WARP，直接纯 CPU + 256px 提速 4 倍
    if (hw.isRemoteSession || hw.gpuClass == GpuAdapterClass::NoneOrSoftware) {
        plan.useDirectMlGpu = false;
        plan.maxInferSide = 256;
        return plan;
    }

    // 3. 独立显卡 (>= 1.5GB 独显)：满血 512px 独占 D3D11 DirectML GPU（退出显式 Close + Trim）
    if (hw.gpuClass == GpuAdapterClass::Discrete) {
        plan.useDirectMlGpu = true;
        plan.maxInferSide = (tier == MemoryTier::Constrained) ? 384 : 512;
        return plan;
    }

    // 4. 集成核显 (共享内存)：
    //    - Win10 老核显驱动或 <=8GB 内存设备：走安全 CPU 256px，杜绝旧驱动 DirectML TDR 黑屏与共享内存打爆
    //    - Win11 + >=12GB 现代核显 (如 Intel Iris Xe / AMD Radeon 780M)：走独占 D3D11 DirectML GPU 384px，
    //      相比 512px 减少 44% 共享显存峰值，退场 Trim 立即归还内存
    if (!isWin11OrNewer || tier == MemoryTier::Constrained) {
        plan.useDirectMlGpu = false;
        plan.maxInferSide = 256;
        return plan;
    }

    plan.useDirectMlGpu = true;
    plan.maxInferSide = 384;
    if (tier == MemoryTier::Balanced) {
        plan.idleUnloadTimeoutMs = hw.systemDriveRotational ? 90'000ULL : 60'000ULL;
    } else {
        plan.idleUnloadTimeoutMs = hw.systemDriveRotational ? 120'000ULL : 90'000ULL;
    }
    return plan;
}

/// 纯函数：根据三维硬件画像（内存档位 × 系统/程序/数据三路径盘符介质 × Win10/Win11/RDP）
/// 求解读盘型原生轻量弹窗（剪贴板、搜索等）的统一分级治理策略。
/// 秒级只清 4K 大图、缩略图按盘符分级保活、HDD 防硬缺页常驻轻壳并靠低内存事件兜底。
[[nodiscard]] inline constexpr DiskAwarePopupPolicy resolveDiskAwarePopupPolicy(
    const HostHardwareSnapshot& hw,
    bool exeDriveRotational,
    bool dataDriveRotational) noexcept {
    constexpr uint32_t kPrewarmDelaySsdMs         = 12'000u;
    constexpr uint32_t kPrewarmDelayHddMs         = 30'000u;
    constexpr uint32_t kPreviewTrimConstrainedMs  = 15'000u;
    constexpr uint32_t kPreviewTrimBalancedSsdMs  = 25'000u;
    constexpr uint32_t kPreviewTrimHighSsdMs      = 30'000u;
    constexpr uint32_t kPreviewTrimHddMs          = 45'000u;
    constexpr uint32_t kThumbTrimConstrainedSsdMs = 180'000u;    // 3 分钟
    constexpr uint32_t kThumbTrimBalancedSsdMs    = 600'000u;    // 10 分钟
    constexpr uint32_t kThumbTrimHighSsdMs        = 900'000u;    // 15 分钟
    constexpr uint32_t kThumbTrimHddBaseMs        = 1'200'000u;  // 20 分钟
    constexpr uint32_t kThumbTrimHddHighMs        = 1'800'000u;  // 30 分钟
    constexpr uint32_t kWindowPurgeConstrainedMs  = 300'000u;    // 5 分钟
    constexpr uint32_t kWindowPurgeBalancedSsdMs  = 1'200'000u;  // 20 分钟
    constexpr uint32_t kWindowPurgeHighSsdMs      = 1'800'000u;  // 30 分钟

    const MemoryTier tier = classifyMemoryTier(hw.totalPhysMemoryBytes);
    const bool onHdd = hw.systemDriveRotational || exeDriveRotational || dataDriveRotational;
    const bool isWin10 = (hw.osBuildNumber < resource_profile_detail::kWin11FirstBuild);

    DiskAwarePopupPolicy p{};
    p.memoryTier = tier;
    p.effectiveRotationalStorage = onHdd;
    p.isWin10LegacyChrome = isWin10;
    p.useBackgroundIoForPrefetch = true;
    p.prewarmDelayMs = onHdd ? kPrewarmDelayHddMs : kPrewarmDelaySsdMs;

    if (onHdd) {
        // HDD 专项分层（覆盖 C 盘/程序盘/数据盘任一为机械盘的 26.4% 设备）：
        // 1. 严禁 25s 清光轻量缩略图与频繁 purgeWindow + trimWorkingSet 触发页面文件硬缺页；
        // 2. 仍快速释放重型 4K 预览大图（45s），热窗长保活（windowPurgeIdleMs = 0）由系统低内存事件兜底回收；
        // 3. 受限 <=10GB 内存仅做 0 私有内存 OS 文件缓存预读；>=12GB 错峰预热轻运行时消灭首次 1~4s 冷卡。
        p.prewarmMode = (tier == MemoryTier::Constrained)
            ? DiskAwarePrewarmMode::OsCachePrefetchOnly
            : DiskAwarePrewarmMode::PrefetchAndWarmRuntime;
        p.previewTrimIdleMs = kPreviewTrimHddMs;
        p.thumbTrimIdleMs = (tier == MemoryTier::HighCapacity) ? kThumbTrimHddHighMs : kThumbTrimHddBaseMs;
        p.maxThumbEntries = (tier == MemoryTier::Constrained)
            ? 36u
            : ((tier == MemoryTier::HighCapacity) ? 96u : 72u);
        p.keepHotThumbsOnTrim = (tier == MemoryTier::Constrained)
            ? 16u
            : ((tier == MemoryTier::HighCapacity) ? 32u : 24u);
        p.windowPurgeIdleMs = 0u;
        p.trimWorkingSetOnPurge = false;
        p.appMetaBatchLimit = 8u;
        return p;
    }

    // 纯 SSD / NVMe 分层
    switch (tier) {
        case MemoryTier::Constrained:
            p.prewarmMode = DiskAwarePrewarmMode::None;
            p.previewTrimIdleMs = kPreviewTrimConstrainedMs;
            p.thumbTrimIdleMs = kThumbTrimConstrainedSsdMs;
            p.maxThumbEntries = 32u;
            p.keepHotThumbsOnTrim = 0u;
            p.windowPurgeIdleMs = kWindowPurgeConstrainedMs;
            p.trimWorkingSetOnPurge = true;
            p.appMetaBatchLimit = 16u;
            break;

        case MemoryTier::HighCapacity:
            p.prewarmMode = hw.isRemoteSession
                ? DiskAwarePrewarmMode::OsCachePrefetchOnly
                : DiskAwarePrewarmMode::PrefetchAndWarmRuntime;
            p.previewTrimIdleMs = kPreviewTrimHighSsdMs;
            p.thumbTrimIdleMs = kThumbTrimHighSsdMs;
            p.maxThumbEntries = 96u;
            p.keepHotThumbsOnTrim = 24u;
            p.windowPurgeIdleMs = kWindowPurgeHighSsdMs;
            p.trimWorkingSetOnPurge = true;
            p.appMetaBatchLimit = 24u;
            break;

        case MemoryTier::Balanced:
        default:
            p.prewarmMode = hw.isRemoteSession
                ? DiskAwarePrewarmMode::OsCachePrefetchOnly
                : DiskAwarePrewarmMode::PrefetchAndWarmRuntime;
            p.previewTrimIdleMs = kPreviewTrimBalancedSsdMs;
            p.thumbTrimIdleMs = kThumbTrimBalancedSsdMs;
            p.maxThumbEntries = 72u;
            p.keepHotThumbsOnTrim = 16u;
            p.windowPurgeIdleMs = kWindowPurgeBalancedSsdMs;
            p.trimWorkingSetOnPurge = true;
            p.appMetaBatchLimit = 24u;
            break;
    }
    return p;
}

[[nodiscard]] inline constexpr const char* prewarmModeToString(DiskAwarePrewarmMode mode) noexcept {
    switch (mode) {
        case DiskAwarePrewarmMode::None:                   return "none";
        case DiskAwarePrewarmMode::OsCachePrefetchOnly:    return "os_cache_prefetch";
        case DiskAwarePrewarmMode::PrefetchAndWarmRuntime: return "prefetch_and_warm_runtime";
        default:                                           return "none";
    }
}

/// 纯函数：根据录屏输出目标磁盘介质 (HDD vs SSD) 与内存层级计算 FFmpeg AVIO 顺序写缓冲大小
[[nodiscard]] inline constexpr int resolveRecordingAvioBufferBytes(
    bool outputDriveRotational,
    MemoryTier tier) noexcept {
    if (outputDriveRotational) {
        // 机械硬盘优先采用 512KB~1MB 顺序大块聚合写盘，大幅减少磁头随机寻道并避免录屏掉帧
        return (tier == MemoryTier::Constrained) ? (512 * 1024) : (1024 * 1024);
    }
    // SSD / NVMe 采用轻量 256KB 写缓冲，低提交内存且顺序写入极速
    return 256 * 1024;
}

/// 纯函数：基于主机硬件快照计算全链路自适应内存与回收预算
[[nodiscard]] inline constexpr AdaptiveResourceBudgets computeAdaptiveResourceBudgets(
    const HostHardwareSnapshot& hw) noexcept {
    using resource_profile_detail::kMiB;
    const MemoryTier tier = classifyMemoryTier(hw.totalPhysMemoryBytes);
    const bool isWin11OrNewer = (hw.osBuildNumber >= resource_profile_detail::kWin11FirstBuild);

    AdaptiveResourceBudgets b{};
    b.memoryTier = tier;
    b.inpaintPlan = resolveInpaintExecutionPlan(hw);
    b.idleComUnloadGraceMs = isWin11OrNewer ? 10'000u : 15'000u;
    b.reducedGpuEffects =
        hw.isRemoteSession ||
        hw.gpuClass == GpuAdapterClass::NoneOrSoftware ||
        !isWin11OrNewer;

    switch (tier) {
        case MemoryTier::Constrained:
            b.pinHotPixelBudgetBytes       = 96ULL * kMiB;
            b.pinWarmCompressIdleMs        = 15'000ULL;
            b.pinAutoWarmupMaxPixels       = 2'100'000ULL;  // ~1080p
            b.pinAutoWarmupMaxActivePins   = 3u;
            b.captureHistoryMaxMemoryBytes = 16ULL * kMiB;
            b.inpaintCacheMaxBytes         = 8ULL * kMiB;
            b.inpaintCacheMaxEntries       = 12u;
            b.ocrWorkerIdleSeconds         = 60;
            b.idleTrimCooldownMs           = 45'000ULL;
            b.idlePrivateWsWatermarkBytes  = 10ULL * kMiB;
            b.idleTotalWsWatermarkBytes    = 18ULL * kMiB;
            b.searchIdleDestroyMs          = 300'000u;   // 5 分钟
            b.trayIdleDestroyMs            = 120'000u;   // 2 分钟
            b.clipboardIdleDestroyMs       = 180'000u;   // 3 分钟
            b.overlayCompositorIdleReleaseMs = 15'000u;  // 15 秒释放手势/聚光灯 D3D11/DComp 设备
            break;

        case MemoryTier::HighCapacity:
            b.pinHotPixelBudgetBytes       = 384ULL * kMiB;
            b.pinWarmCompressIdleMs        = 45'000ULL;
            b.pinAutoWarmupMaxPixels       = 4'500'000ULL;
            b.pinAutoWarmupMaxActivePins   = 8u;
            b.captureHistoryMaxMemoryBytes = 48ULL * kMiB;
            b.inpaintCacheMaxBytes         = 36ULL * kMiB;
            b.inpaintCacheMaxEntries       = 48u;
            b.ocrWorkerIdleSeconds         = hw.isRemoteSession ? 60 : 300;
            b.idleTrimCooldownMs           = 90'000ULL;
            b.idlePrivateWsWatermarkBytes  = 18ULL * kMiB;
            b.idleTotalWsWatermarkBytes    = 30ULL * kMiB;
            b.searchIdleDestroyMs          = 1'200'000u; // 20 分钟
            b.trayIdleDestroyMs            = 300'000u;   // 5 分钟
            b.clipboardIdleDestroyMs       = 600'000u;   // 10 分钟
            b.overlayCompositorIdleReleaseMs = 45'000u;  // 45 秒释放手势/聚光灯 D3D11/DComp 设备
            break;

        case MemoryTier::Balanced:
        default:
            b.pinHotPixelBudgetBytes       = 224ULL * kMiB;
            b.pinWarmCompressIdleMs        = 30'000ULL;
            b.pinAutoWarmupMaxPixels       = 3'800'000ULL;
            b.pinAutoWarmupMaxActivePins   = 6u;
            b.captureHistoryMaxMemoryBytes = 32ULL * kMiB;
            b.inpaintCacheMaxBytes         = 20ULL * kMiB;
            b.inpaintCacheMaxEntries       = 24u;
            b.ocrWorkerIdleSeconds         = hw.isRemoteSession ? 60 : 300;
            b.idleTrimCooldownMs           = 60'000ULL;
            b.idlePrivateWsWatermarkBytes  = 14ULL * kMiB;
            b.idleTotalWsWatermarkBytes    = 24ULL * kMiB;
            b.searchIdleDestroyMs          = 600'000u;   // 10 分钟
            b.trayIdleDestroyMs            = 180'000u;   // 3 分钟
            b.clipboardIdleDestroyMs       = 300'000u;   // 5 分钟
            b.overlayCompositorIdleReleaseMs = 25'000u;  // 25 秒释放手势/聚光灯 D3D11/DComp 设备
            break;
    }

    // 机械硬盘 (HDD) 专项保护：避免高频工作集清空把常驻代码/数据页反复踢入机械盘页面文件造成硬缺页卡顿，
    // 同时延长原生窗口保活周期以减少机械盘冷重载次数，降低统计文件定时刷盘频率。
    if (hw.systemDriveRotational) {
        if (b.idleTrimCooldownMs < 120'000ULL) {
            b.idleTrimCooldownMs = 120'000ULL;
        }
        b.idlePrivateWsWatermarkBytes += 4ULL * kMiB;
        b.idleTotalWsWatermarkBytes += 6ULL * kMiB;
        b.searchIdleDestroyMs += 600'000u;
        b.trayIdleDestroyMs += 180'000u;
        b.clipboardIdleDestroyMs += 300'000u;
        b.statsSaveIntervalMs = 300'000u;
    } else {
        b.statsSaveIntervalMs = 180'000u;
    }

    return b;
}

/// 跨窗体与子进程固定内存治理阈值（SSOT，供运行时与内存策略透明看板共用）
struct ResourceGovernanceConstants {
    static constexpr uint32_t kSettingsIdleDestroySsdMin = 3u;
    static constexpr uint32_t kSettingsIdleDestroyHddMin = 45u;
    static constexpr uint32_t kClipboardSuspendSec       = 25u;
    static constexpr uint32_t kQuickLookSuspendSec       = 15u;
    static constexpr uint32_t kQuickLookIdleDestroySec   = 90u;
    static constexpr uint32_t kSearchSuspendSec          = 25u;
    static constexpr uint32_t kTraySuspendSec            = 30u;
    static constexpr uint32_t kOcrWorkerSoftTrimSec      = 90u;
    static constexpr uint32_t kOcrWorkerAutoExitCapSec   = 90u;
    static constexpr uint32_t kDeepOcrIdleUnloadSec      = 120u;
    static constexpr uint32_t kSearchHistoryMaxRecords   = 1000u;
    static constexpr uint32_t kClipboardThumbMaxEdgePx   = 360u;

    // GPUI 0.3 四级双模内存治理 SSOT 阈值（与 src/ui_gpui/gpui_host/src/memory_governor.rs 1:1 对齐）
    static constexpr uint32_t kGpuiPopupIdleDestroySsdSec     = 45u;
    static constexpr uint32_t kGpuiPopupIdleDestroyHddSec     = 120u;
    static constexpr uint32_t kGpuiSearchIdleDestroySsdSec    = 180u;
    static constexpr uint32_t kGpuiSearchIdleDestroyHddSec    = 600u;
    static constexpr uint32_t kGpuiQuickLookIdleDestroySsdSec = 45u;
    static constexpr uint32_t kGpuiQuickLookIdleDestroyHddSec = 120u;
    static constexpr uint32_t kGpuiIdleExitSsdConstrainedSec  = 45u;
    static constexpr uint32_t kGpuiIdleExitSsdBalancedSec     = 90u;
    static constexpr uint32_t kGpuiIdleExitSsdHighCapacitySec = 180u;
    static constexpr uint32_t kGpuiIdleExitHddSec             = 600u;
};

[[nodiscard]] inline constexpr const char* defaultGpuiMemoryPolicyId(MemoryTier tier) noexcept {
    switch (tier) {
        case MemoryTier::Constrained:  return "auto_exit";
        case MemoryTier::HighCapacity:
        case MemoryTier::Balanced:
        default:                       return "warm_standby";
    }
}

/// 联动用户「内存策略 (gpuiMemoryPolicy)」收敛 OCR Worker 退场超时（SSOT）
[[nodiscard]] inline constexpr int resolvePolicyAdjustedOcrWorkerIdleSeconds(
    int hardwareBaseIdleSec,
    std::string_view memoryPolicyId) noexcept {
    const int safeBase = (hardwareBaseIdleSec < 1) ? 1 : hardwareBaseIdleSec;
    constexpr int kCap = static_cast<int>(ResourceGovernanceConstants::kOcrWorkerAutoExitCapSec);
    if (memoryPolicyId == "auto_exit") {
        return (safeBase < kCap) ? safeBase : kCap;
    }
    return safeBase;
}

[[nodiscard]] inline constexpr const char* memoryTierToString(MemoryTier tier) noexcept {
    switch (tier) {
        case MemoryTier::Constrained:  return "constrained";
        case MemoryTier::HighCapacity: return "high_capacity";
        case MemoryTier::Balanced:
        default:                       return "balanced";
    }
}

[[nodiscard]] inline constexpr const char* gpuAdapterClassToString(GpuAdapterClass gpu) noexcept {
    switch (gpu) {
        case GpuAdapterClass::Discrete:       return "discrete";
        case GpuAdapterClass::Integrated:     return "integrated";
        case GpuAdapterClass::NoneOrSoftware:
        default:                              return "software";
    }
}

/// 面向前端「内存策略」只读透明看板的完整资源治理快照（纯值对象，无外部依赖）
struct ResourceProfileSnapshot {
    HostHardwareSnapshot hardware{};
    AdaptiveResourceBudgets budgets{};
    bool appDataOnHdd = false;
    uint32_t totalMemoryGB = 16u;
    uint32_t dedicatedVramMB = 0u;
    uint32_t settingsIdleDestroyMin = ResourceGovernanceConstants::kSettingsIdleDestroySsdMin;
    uint32_t gpuiIdleExitSsdSec = ResourceGovernanceConstants::kGpuiIdleExitSsdBalancedSec;
    bool hddPagefileGuardActive = false;
};

/// 纯函数：基于硬件快照与应用数据盘介质，生成「内存策略」页的确定性策略快照
[[nodiscard]] inline constexpr ResourceProfileSnapshot buildResourceProfileSnapshot(
    const HostHardwareSnapshot& hw,
    bool appDataOnHdd) noexcept {
    ResourceProfileSnapshot out{};
    out.hardware = hw;
    out.budgets = computeAdaptiveResourceBudgets(hw);
    out.appDataOnHdd = appDataOnHdd;
    out.totalMemoryGB = static_cast<uint32_t>(
        (hw.totalPhysMemoryBytes + (resource_profile_detail::kGiB / 2ULL)) / resource_profile_detail::kGiB);
    out.dedicatedVramMB = static_cast<uint32_t>(
        hw.bestDedicatedVramBytes / resource_profile_detail::kMiB);
    out.settingsIdleDestroyMin = appDataOnHdd
        ? ResourceGovernanceConstants::kSettingsIdleDestroyHddMin
        : ResourceGovernanceConstants::kSettingsIdleDestroySsdMin;
    switch (out.budgets.memoryTier) {
        case MemoryTier::Constrained:
            out.gpuiIdleExitSsdSec = ResourceGovernanceConstants::kGpuiIdleExitSsdConstrainedSec;
            break;
        case MemoryTier::HighCapacity:
            out.gpuiIdleExitSsdSec = ResourceGovernanceConstants::kGpuiIdleExitSsdHighCapacitySec;
            break;
        case MemoryTier::Balanced:
        default:
            out.gpuiIdleExitSsdSec = ResourceGovernanceConstants::kGpuiIdleExitSsdBalancedSec;
            break;
    }
    out.hddPagefileGuardActive = hw.systemDriveRotational;
    return out;
}

/// 探测并进程级缓存当前主机基础硬件画像（零图形 DLL 加载，仅内存/OS版本/系统盘类型/RDP）
inline const HostHardwareSnapshot& currentHostHardwareSnapshot() noexcept {
    static const HostHardwareSnapshot s_snapshot = []() {
        HostHardwareSnapshot hw{};
        MEMORYSTATUSEX mem{};
        mem.dwLength = sizeof(mem);
        if (GlobalMemoryStatusEx(&mem) && mem.ullTotalPhys > 0) {
            hw.totalPhysMemoryBytes = static_cast<uint64_t>(mem.ullTotalPhys);
        }
        hw.osBuildNumber = resource_profile_detail::queryWindowsBuildNumber();
        hw.isRemoteSession = (GetSystemMetrics(SM_REMOTESESSION) != 0);

        wchar_t winDir[MAX_PATH]{};
        if (GetWindowsDirectoryW(winDir, MAX_PATH) > 0) {
            hw.systemDriveRotational = WinUtils::isPathOnRotationalDisk(std::filesystem::path(winDir));
        }
        return hw;
    }();
    return s_snapshot;
}

/// 按需懒探测含 GPU 能力的完整主机硬件画像（冷启动绝不调用，仅 AI 推理或内存策略看板按需触发一次并缓存）
inline const HostHardwareSnapshot& currentFullHostHardwareSnapshot() noexcept {
    static const HostHardwareSnapshot s_full = []() {
        HostHardwareSnapshot hw = currentHostHardwareSnapshot();
        resource_profile_detail::probeBestGpuAdapter(hw.gpuClass, hw.bestDedicatedVramBytes);
        return hw;
    }();
    return s_full;
}

/// 按需懒探测当前主机 GPU 能力与 AI 修复执行计划（仅在真正使用 AI 模型时触发一次 DXGI 枚举）
inline const InpaintExecutionPlan& currentInpaintExecutionPlan() noexcept {
    static const InpaintExecutionPlan s_plan =
        resolveInpaintExecutionPlan(currentFullHostHardwareSnapshot());
    return s_plan;
}

/// 获取程序可执行文件所在盘符是否为机械硬盘（进程级单次缓存，覆盖“C 盘 SSD + D 盘 HDD 安装”场景）
inline bool currentExeDriveRotational() noexcept {
    static const bool s_exeRotational = []() noexcept {
        try {
            return WinUtils::isPathOnRotationalDisk(WinUtils::getExeDirectory());
        } catch (...) {
            return false;
        }
    }();
    return s_exeRotational;
}

/// 获取应用数据目录所在盘符是否为机械硬盘（进程级单次缓存，避免热路径重复 IOCTL）
inline bool currentAppDataDriveRotational() noexcept {
    static const bool s_appDataRotational = []() noexcept {
        try {
            return WinUtils::isPathOnRotationalDisk(WinUtils::getAppDataDirectory());
        } catch (...) {
            return false;
        }
    }();
    return s_appDataRotational;
}

/// 按当前主机物理内存档位返回默认 GPUI 内存策略（<=10GB: auto_exit；>=16GB: warm_standby）
inline const char* currentDefaultGpuiMemoryPolicyId() noexcept {
    static const char* const s_defaultPolicy =
        defaultGpuiMemoryPolicyId(computeAdaptiveResourceBudgets(currentHostHardwareSnapshot()).memoryTier);
    return s_defaultPolicy;
}

/// 按调用方数据目录精准解析读盘型原生弹窗治理策略（各自传入自身 dataDir，互不耦合）
inline DiskAwarePopupPolicy currentDiskAwarePopupPolicy(
    const std::filesystem::path& dataDir = {}) noexcept {
    const HostHardwareSnapshot& hw = currentHostHardwareSnapshot();
    const bool exeOnHdd = currentExeDriveRotational();
    bool dataOnHdd = exeOnHdd;
    try {
        const std::filesystem::path targetDir = dataDir.empty() ? WinUtils::getAppDataDirectory() : dataDir;
        dataOnHdd = WinUtils::isPathOnRotationalDisk(targetDir);
    } catch (...) {
        dataOnHdd = hw.systemDriveRotational;
    }
    return resolveDiskAwarePopupPolicy(hw, exeOnHdd, dataOnHdd);
}

/// 搜索窗口隐藏后延迟挂起渲染的宽限时长纯策略（SSOT，100% 离线可单测）：
/// - 开启「搜索窗口常驻秒开」：返回 0，永不挂起，真正兑现 0ms 瞬开；
/// - Constrained (<=10GB)：维持 25s，低内存设备继续守住待机内存底线；
/// - Balanced：SSD 120s / HDD 180s；HighCapacity：SSD 180s / HDD 300s，显著降低频繁呼出时的恢复等待。
[[nodiscard]] inline constexpr uint32_t resolveSearchSuspendDelayMs(
    bool keepWindowResident, MemoryTier tier, bool onHdd) noexcept {
    if (keepWindowResident) return 0u;
    switch (tier) {
        case MemoryTier::Constrained:
            return 25'000u;
        case MemoryTier::Balanced:
            return onHdd ? 180'000u : 120'000u;
        case MemoryTier::HighCapacity:
            return onHdd ? 300'000u : 180'000u;
    }
    return 25'000u;
}

/// 获取当前主机自适应资源治理预算单例（SSOT，冷启动 0 额外图形 DLL 加载）
inline const AdaptiveResourceBudgets& currentAdaptiveResourceBudgets() noexcept {
    static const AdaptiveResourceBudgets s_budgets =
        computeAdaptiveResourceBudgets(currentHostHardwareSnapshot());
    return s_budgets;
}

/// 按需检测原生渲染层是否应启用轻量 GPU 合成降级模式（RDP / 虚拟机软件显卡 / Win10 老合成器自动降级重度模糊）
inline bool currentReducedGpuEffects() noexcept {
    static const bool s_reduced = []() {
        const HostHardwareSnapshot& baseHw = currentHostHardwareSnapshot();
        if (baseHw.isRemoteSession || baseHw.osBuildNumber < resource_profile_detail::kWin11FirstBuild) {
            return true;
        }
        return currentFullHostHardwareSnapshot().gpuClass == GpuAdapterClass::NoneOrSoftware;
    }();
    return s_reduced;
}

/// OpenCV 并行线程上限治理角色（严格区分常驻桌面宿主与独立短生命周期 OCR 子进程）
enum class OpenCvConcurrencyRole : uint8_t {
    MainHostDesktop  = 0,  ///< Tools3000.exe 常驻桌面宿主（截图/拼图/美化等零星操作，严控 ConcRT 线程膨胀）
    OcrWorkerProcess = 1   ///< 独立短命 --worker=ocr 子进程（保留更高并行吞吐，任务结束后随进程退出 100% 回收）
};

namespace OpenCvConcurrencyConstants {
    inline constexpr unsigned int kMainHostMinThreads  = 2u;
    inline constexpr unsigned int kMainHostMaxThreads  = 4u;
    inline constexpr unsigned int kMainHostCoreDivisor = 4u;

    inline constexpr unsigned int kOcrWorkerMinThreads  = 2u;
    inline constexpr unsigned int kOcrWorkerMaxThreads  = 8u;
    inline constexpr unsigned int kOcrWorkerCoreDivisor = 2u;
}  // namespace OpenCvConcurrencyConstants

/// 纯函数：按宿主角色与 CPU 逻辑核数计算 OpenCV ConcRT 并行线程上限 (SSOT)。
/// - MainHostDesktop: clamp(hw / 4, 2, 4)
///   * 0/1/2/4/8 核 -> 2；12 核 -> 3；16/24/32+ 核 -> 4
///   * 既满足 OpenCV HAVE_CONCURRENCY 要求（>= 2，避免退化单线程），又彻底杜绝在 16~32 核主机上
///     因零星截图操作常驻拉起 20+ 条 CONCRT140.dll 线程与数百个匿名 Event 句柄。
/// - OcrWorkerProcess: clamp(hw / 2, 2, 8)
///   * 保障独立短命 OCR 进程吞吐不被主进程限流误伤，同时限制 32~64 核主机过度争抢。
[[nodiscard]] inline constexpr int resolveOpenCvThreadLimit(
    unsigned int hardwareConcurrency,
    OpenCvConcurrencyRole role = OpenCvConcurrencyRole::MainHostDesktop) noexcept {
    if (role == OpenCvConcurrencyRole::OcrWorkerProcess) {
        const unsigned int scaled = hardwareConcurrency / OpenCvConcurrencyConstants::kOcrWorkerCoreDivisor;
        return static_cast<int>(std::clamp(
            scaled,
            OpenCvConcurrencyConstants::kOcrWorkerMinThreads,
            OpenCvConcurrencyConstants::kOcrWorkerMaxThreads));
    }
    const unsigned int scaled = hardwareConcurrency / OpenCvConcurrencyConstants::kMainHostCoreDivisor;
    return static_cast<int>(std::clamp(
        scaled,
        OpenCvConcurrencyConstants::kMainHostMinThreads,
        OpenCvConcurrencyConstants::kMainHostMaxThreads));
}

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_SYSTEM_RESOURCE_PROFILE_H
