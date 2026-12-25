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

#include "capture/MarkupEngine.h"

#include <cstddef>
#include <cstdint>
#include <filesystem>
#include <nlohmann/json.hpp>
#include <opencv2/core.hpp>
#include <string>
#include <vector>

namespace tools3000::capture {

class MarkupSidecarStore {
public:
    static constexpr int kSidecarSchemaVersion = 1;
    static constexpr size_t kDefaultMaxEntries = 100;
    static constexpr uint64_t kDefaultMaxTotalBytes = 120ULL * 1024ULL * 1024ULL;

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

    /// 原子保存矢量 Sidecar（.base.png + .t3kmark.json）并执行有界 LRU 清理。
    /// 仅当 renderedImage、cleanBaseImage 非空且 elements 非空时执行保存。
    static bool saveSidecar(const cv::Mat& renderedImage,
                            const cv::Mat& cleanBaseImage,
                            const std::vector<MarkupElement>& elements);

    /// 按成品图像矩阵查询并加载干净底图与完整矢量图层（命中时更新 LRU 访问时间戳）。
    static bool loadSidecarForMat(const cv::Mat& renderedImage,
                                  cv::Mat& outCleanBase,
                                  std::vector<MarkupElement>& outElements);

    /// 按图像文件路径加载干净底图与完整矢量图层（可选返回解码后的原始成品图避免重复读盘）。
    static bool loadSidecarForImageFile(const std::filesystem::path& pngPath,
                                        cv::Mat& outCleanBase,
                                        std::vector<MarkupElement>& outElements,
                                        cv::Mat* outLoadedImage = nullptr);

    /// 将完整 MarkupElement 矢量数组序列化为 version=1 的标准 JSON 文档。
    static nlohmann::json serializeElementsToJson(const std::vector<MarkupElement>& elements,
                                                  int baseWidth,
                                                  int baseHeight);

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
