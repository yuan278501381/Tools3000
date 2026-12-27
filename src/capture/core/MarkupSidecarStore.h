#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// MarkupSidecarStore.h — 截图标注非破坏性矢量 Sidecar 持久层
//
// 核心职责 (SSOT / Issue #464):
//   1. 基于解码后图像的标准化 BGRA 像素 SHA-256 建立内容主键，彻底解耦不同 PNG 编码器
//      (OpenCV / WIC / ClipboardManager) 产生的字节流差异，实现剪贴板图片 100% 像素级关联；
//   2. 完整无损序列化/反序列化 MarkupElement 矢量图层至 <hash>.t3kmark.json (version=1)，
//      并配套原子落盘无损干净底图 <hash>.base.png；
//   3. 存储目录严格遵循 WinUtils::getAppDataDirectory() / L"capture_sidecars" 便携路径 SSOT；
//   4. 实施有界 LRU 自动淘汰（默认最多 100 份且总占用 <= 120 MB）。
//
// Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_MARKUPSIDECARSTORE_H
#define TOOLS3000_CAPTURE_MARKUPSIDECARSTORE_H

#include "capture/core/MarkupEngine.h"

#include <cstddef>
#include <cstdint>
#include <filesystem>
#include <nlohmann/json.hpp>
#include <opencv2/core.hpp>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::capture {

struct SidecarStorageStats {
    size_t entryCount = 0;
    uint64_t totalBytes = 0;
};

class MarkupSidecarStore {
public:
    static constexpr int kSidecarSchemaVersion = 1;
    static constexpr size_t kDefaultMaxEntries = 100;
    static constexpr uint64_t kDefaultMaxTotalBytes = 120ULL * 1024ULL * 1024ULL;
    static constexpr const char* kKeepEditableLayersConfigKey = "/capture/keepEditableLayers";
    static constexpr const char* kReannotateClipboardPolicyConfigKey = "/capture/reannotateClipboardPolicy";
    static constexpr const char* kReannotatePolicyAppend = "append";
    static constexpr const char* kReannotatePolicyReplaceBase = "replace_base";

    /// 读取隐私开关 /capture/keepEditableLayers（默认 true）。关闭后禁止落盘任何矢量图层与未打码底图。
    static bool isEnabled();

    /// 归一化重复编辑同一底图时的剪贴板版本策略："append"（默认）| "replace_base"
    static std::string normalizeReannotateClipboardPolicy(std::string_view raw);

    /// 读取当前生效的 /capture/reannotateClipboardPolicy（默认 "append"）
    static std::string configuredReannotateClipboardPolicy();

    /// 当前是否处于「按同一底图原位覆盖剪贴板记录」策略
    static bool isReplaceBaseClipboardPolicy();

    /// 计算图像的标准化 BGRA 像素 SHA-256 十六进制签名（64 位小写 hex）。
    /// 标准化规则：统一转换为 8-bit 4 通道 BGRA，并将全透明像素 (A == 0) 的 RGB 归零，
    /// 确保不同编码器、不同压缩级别写出的等价图像产生 100% 一致的稳定哈希。
    static std::string computeImagePixelHashHex(const cv::Mat& img);

    /// 以宽字符安全方式从磁盘读取图像（保留原始通道与 Alpha 信息，支持任意 Unicode 路径）。
    static bool loadImageFileAsMat(const std::filesystem::path& imagePath, cv::Mat& outImage);

    /// 查询给定图像文件是否命中有效的矢量 Sidecar（.t3kmark.json + .base.png 成对存在）。
    static bool hasSidecarForImageFile(const std::filesystem::path& pngPath);

    /// 查询给定成品图像矩阵是否命中有效的矢量 Sidecar。
    static bool hasSidecarForMat(const cv::Mat& renderedImage);

    /// 原子保存矢量 Sidecar（.base.png + .t3kmark.json，包含 baseHash）并执行有界 LRU 清理。
    /// 仅当 isEnabled() 为 true、renderedImage/cleanBaseImage 非空且 elements 非空时执行保存。
    static bool saveSidecar(const cv::Mat& renderedImage,
                            const cv::Mat& cleanBaseImage,
                            const std::vector<MarkupElement>& elements,
                            std::string* outRenderedHash = nullptr,
                            std::string* outBaseHash = nullptr);

    /// 统计当前 capture_sidecars/ 目录下的 Sidecar 份数与磁盘总占用字节数。
    static SidecarStorageStats getStorageStats();

    /// 物理清空 capture_sidecars/ 下全部 .t3kmark.json 与 .base.png，返回实际清理的份数与字节数。
    static SidecarStorageStats clearAllSidecars();

    /// 按 64 位小写 SHA-256 哈希精准物理删除单条 Sidecar（.t3kmark.json + .base.png）。
    static bool deleteSidecarByHashHex(const std::string& renderedHashHex);

    /// 按成品图像矩阵精准物理删除对应 Sidecar。
    static bool deleteSidecarForMat(const cv::Mat& renderedImage);

    /// 按磁盘图片路径解码标准化像素计算 renderedHash，精准物理删除对应 Sidecar。
    static bool deleteSidecarForImageFile(const std::filesystem::path& imagePath);

    /// 按内存 PNG 字节流解码标准化像素计算 renderedHash，精准物理删除对应 Sidecar。
    static bool deleteSidecarForPngBytes(const std::vector<uint8_t>& pngBytes);

    /// 清理同一 baseHash 下的其他历史版本 Sidecar（保留 keepRenderedHash），返回清理份数。
    static size_t pruneOtherSidecarsForBaseHash(const std::string& baseHash,
                                                const std::string& keepRenderedHash);

    /// 离线还原贴图用无水印干净合成图与可编辑矢量图层（供 F3 / 剪贴板 / 历史贴图复用）。
    static bool restoreCleanPinFromSidecar(const cv::Mat& renderedImage,
                                           cv::Mat& outCleanRendered,
                                           cv::Mat& outCleanBase,
                                           std::vector<MarkupElement>& outElements);

    /// 解析纯净底图分组键与当前剪贴板覆盖策略（供各导出出口统一透传）。
    static std::string resolveBaseGroupKey(const cv::Mat& cleanBaseImage,
                                           const std::vector<MarkupElement>& elements,
                                           bool& outReplaceSameGroup);

    /// 用同一份已压印水印的成品图保存 Sidecar，并在 replace_base 策略下清理同底图旧版本。
    static bool saveSidecarAndPruneIfReplaceBase(const cv::Mat& exportedImage,
                                                 const cv::Mat& cleanBaseImage,
                                                 const std::vector<MarkupElement>& elements,
                                                 bool replaceSameBase);

    /// 注册 capture.getEditableLayersStats / capture.clearEditableLayers RPC 处理器。
    static void registerEditableLayersRpcHandlers();

    /// 将剪贴板删除联动清理任务投递到受控单后台队列（0 阻塞 UI 线程，支持优雅关闭 join）。
    static void enqueueAsyncDeleteForImages(std::vector<std::filesystem::path> imagePaths,
                                            std::vector<std::vector<uint8_t>> preloadedPngBytes = {});

    /// 模块卸载时优雅停止并 join 异步 Sidecar 清理工作线程。
    static void shutdownAsyncDeleteWorker();

    /// 按成品图像矩阵查询并加载干净底图与完整矢量图层（命中时更新 LRU 访问时间戳）。
    static bool loadSidecarForMat(const cv::Mat& renderedImage,
                                  cv::Mat& outCleanBase,
                                  std::vector<MarkupElement>& outElements);

    /// 按图像文件路径加载干净底图与完整矢量图层（可选返回解码后的原始成品图避免重复读盘）。
    static bool loadSidecarForImageFile(const std::filesystem::path& pngPath,
                                        cv::Mat& outCleanBase,
                                        std::vector<MarkupElement>& outElements,
                                        cv::Mat* outLoadedImage = nullptr);

    /// 将完整 MarkupElement 矢量数组序列化为 version=1 的标准 JSON 文档（可选写入 baseHash）。
    static nlohmann::json serializeElementsToJson(const std::vector<MarkupElement>& elements,
                                                  int baseWidth,
                                                  int baseHeight,
                                                  const std::string& baseHash = {});

    /// 从 JSON 文档无损反序列化 MarkupElement 矢量数组。
    static bool deserializeElementsFromJson(const nlohmann::json& j,
                                            std::vector<MarkupElement>& outElements,
                                            int* outBaseWidth = nullptr,
                                            int* outBaseHeight = nullptr);

    /// 获取当前生效的 Sidecar 存储目录（默认 WinUtils::getAppDataDirectory() / L"capture_sidecars"）。
    static std::filesystem::path getStorageDirectory();

    /// 单元测试专用：隔离覆盖存储目录（传空路径恢复默认）。
    static void setStorageDirectoryForTesting(const std::filesystem::path& dir);

    /// 单元测试专用：覆盖有界 LRU 上限（传 0 恢复默认）。
    static void setRetentionLimitsForTesting(size_t maxEntries, uint64_t maxTotalBytes);

    /// 单元测试专用：重置全部测试覆盖参数。
    static void resetTestingOverrides();
};

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_MARKUPSIDECARSTORE_H
