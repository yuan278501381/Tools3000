#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CpuOffscreenRasterizer.h — 纯 CPU DirectWrite 与解析 SDF 抗锯齿离屏合成原语 (SSOT)
//
// 架构目标:
//   彻底消除后台视频导出线程 (MTA)、时间轴标注与水印合成路径对 d2d1.dll / d3d11.dll /
//   dxgi.dll 的隐式依赖（ID2D1Factory::CreateDCRenderTarget 即便指定 SOFTWARE 仍会
//   内部调用 D3D11CreateDevice -> dxgi.dll 全局锁，在 Windows Server / RDP / 无头环境
//   中极易发生不可恢复的临界区死锁并带来额外的 WARP 设备初始化开销）。
//   本模块 100% 仅使用纯 CPU DirectWrite (IDWriteGlyphRunAnalysis) 与解析 SDF 抗锯齿
//   几何光栅化直接输出预乘 BGRA (CV_8UC4) 或灰度覆盖蒙版 (CV_8UC1)，零 GDI 句柄、
//   零 GPU 驱动锁、原生兼容 x64 与 ARM64。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CPUOFFSCREENRASTERIZER_H
#define TOOLS3000_CAPTURE_CPUOFFSCREENRASTERIZER_H

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <dwrite.h>
#include <wrl/client.h>

#include <opencv2/core.hpp>

#include <cstdint>
#include <vector>

namespace tools3000::capture::cpu_raster {

/// 线性直通浮点 RGBA 颜色（与 D2D1::ColorF 顺序一致，范围 [0, 1]）
struct CpuColor {
    float r = 1.0f;
    float g = 1.0f;
    float b = 1.0f;
    float a = 1.0f;
};

/// 获取当前线程复用的纯 DirectWrite 工厂（优先 ISOLATED 避免跨进程 FontCache RPC 阻塞）
IDWriteFactory* threadLocalDWriteFactory() noexcept;

/// 严格先于 CoUninitialize() 释放当前线程缓存的 DirectWrite COM 工厂与暂存缓冲区
void releaseThreadLocalCpuRasterizerResources() noexcept;

/// 在预乘 BGRA 画布 (CV_8UC4) 上以解析 SDF 亚像素抗锯齿填充圆角矩形
void fillRoundedRectPremul(
    cv::Mat& dstBgra,
    float x0,
    float y0,
    float x1,
    float y1,
    float radius,
    const CpuColor& color) noexcept;

/// 在预乘 BGRA 画布 (CV_8UC4) 上以解析 SDF 亚像素抗锯齿描边圆角矩形
void strokeRoundedRectPremul(
    cv::Mat& dstBgra,
    float x0,
    float y0,
    float x1,
    float y1,
    float radius,
    float strokeWidth,
    const CpuColor& color) noexcept;

/// 在预乘 BGRA 画布 (CV_8UC4) 上以圆头胶囊抗锯齿绘制虚线圆角矩形描边
void strokeDashedRoundedRectPremul(
    cv::Mat& dstBgra,
    float x0,
    float y0,
    float x1,
    float y1,
    float radius,
    float strokeWidth,
    float dashLenPx,
    float gapLenPx,
    const CpuColor& color) noexcept;

/// 在预乘 BGRA 画布 (CV_8UC4) 上以解析梯度归一化椭圆 SDF 抗锯齿填充椭圆
void fillEllipsePremul(
    cv::Mat& dstBgra,
    float cx,
    float cy,
    float rx,
    float ry,
    const CpuColor& color) noexcept;

/// 在预乘 BGRA 画布 (CV_8UC4) 上以解析梯度归一化椭圆 SDF 抗锯齿描边椭圆
void strokeEllipsePremul(
    cv::Mat& dstBgra,
    float cx,
    float cy,
    float rx,
    float ry,
    float strokeWidth,
    const CpuColor& color) noexcept;

/// 在预乘 BGRA 画布 (CV_8UC4) 上以解析边缘抗锯齿填充任意三角形
void fillTrianglePremul(
    cv::Mat& dstBgra,
    float x0,
    float y0,
    float x1,
    float y1,
    float x2,
    float y2,
    const CpuColor& color) noexcept;

/// 在预乘 BGRA 画布 (CV_8UC4) 上以全局最小胶囊距离场绘制连续圆头抗锯齿折线（拐角与半透明叠尾零黑斑）
void strokeRoundPolylinePremul(
    cv::Mat& dstBgra,
    const std::vector<cv::Point2f>& points,
    float strokeWidth,
    const CpuColor& color) noexcept;

/// 使用纯 CPU DirectWrite (IDWriteGlyphRunAnalysis) 将文本布局光栅化到预乘 BGRA 画布 (CV_8UC4)
bool drawTextLayoutPremul(
    IDWriteFactory* dwFactory,
    IDWriteTextLayout* layout,
    cv::Mat& dstBgra,
    float originX,
    float originY,
    const CpuColor& color,
    const DWRITE_MATRIX* transform = nullptr) noexcept;

/// 使用纯 CPU DirectWrite (IDWriteGlyphRunAnalysis) 将文本布局光栅化到 8-bit 灰度覆盖蒙版 (CV_8UC1)
bool drawTextLayoutAlphaMask(
    IDWriteFactory* dwFactory,
    IDWriteTextLayout* layout,
    cv::Mat& dstAlphaU8,
    float originX,
    float originY,
    const DWRITE_MATRIX* transform = nullptr) noexcept;

/// 将文本布局在指定旋转角下一次性原生光栅化为紧致单瓦片 Alpha 蒙版（供斜向平铺水印 10x 极速复用）
bool rasterizeRotatedTextTileAlpha(
    IDWriteFactory* dwFactory,
    IDWriteTextLayout* layout,
    float textWidth,
    float textHeight,
    float angleDeg,
    cv::Mat& outTileAlphaU8,
    float& outAnchorX,
    float& outAnchorY) noexcept;

/// 将单瓦片灰度 Alpha 蒙版以无过曝 Porter-Duff Over 方式快速合成到目标 8-bit 蒙版画布
void compositeAlphaTile(
    const cv::Mat& tileAlphaU8,
    cv::Mat& dstAlphaU8,
    int dstX,
    int dstY) noexcept;

} // namespace tools3000::capture::cpu_raster

#endif // TOOLS3000_CAPTURE_CPUOFFSCREENRASTERIZER_H
