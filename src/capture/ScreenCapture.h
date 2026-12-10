#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ScreenCapture — 屏幕截图核心引擎
//
// 职责:
//   1. 全屏截图（Windows Graphics Capture API / BitBlt 降级）
//   2. 区域选择（创建选区覆盖层）
//   3. 窗口检测与自动吸附（光标悬停窗口高亮）
//   4. 截图输出到剪贴板/文件/内存
//   5. 多显示器支持
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_SCREENCAPTURE_H
#define TOOLS3000_CAPTURE_SCREENCAPTURE_H

#include <windows.h>
#include <filesystem>
#include <string>
#include <string_view>
#include <memory>
#include <functional>
#include <vector>
#include <cstdint>
#include <atomic>
#include <thread>

// OpenCV 前向声明
namespace cv { class Mat; }

namespace tools3000::capture {

/// 截图格式
enum class ImageFormat {
    PNG,
    JPEG,
    WebP,
    BMP,
};

/// 截图区域
struct CaptureRegion {
    int x = 0;
    int y = 0;
    int width = 0;
    int height = 0;
    float cornerRadius = 0.0f;

    bool isValid() const { return width > 0 && height > 0; }
};

/// 截图选项
struct CaptureOptions {
    ImageFormat format = ImageFormat::PNG;
    int quality = 95;                  // JPEG/WebP 质量 (1-100)
    bool copyToClipboard = true;       // 复制到剪贴板
    bool saveToFile = false;           // 保存到文件
    std::string savePath;              // 保存路径（空则自动生成）
    bool autoNumber = false;           // 标注时自动编号
    bool showCrosshair = false;        // 选区前显示全屏十字对齐线 (默认关闭)
    bool autoDetectWindow = true;      // 光标悬停时检测并吸附窗口
    bool showShortcutHints = true;     // 操作期间在当前显示器左下角显示轻量快捷键提示
    bool autoBypassFullscreen = true;  // 前台处于全屏独占应用时自动免打扰 (默认开启)
    bool includeCursor = false;        // 截图时合成/保留系统鼠标光标 (默认关闭)
    bool recordHistory = true;         // 是否写入截图历史记录 (快捷键 OCR 等瞬态捕获设为 false 防幽灵历史)
    bool autoApplyLastRegion = false;  // 启动截图后自动套用最近一次历史选区（对应全局「复用上次区域截图」热键）
    bool hasInitialRegion = false;     // 启动截图后自动套用指定的固定选区（供设置页「按此选区立即截图」直达）
    RECT initialRegion{};              // 指定的物理虚拟桌面选区坐标
    std::string initialRegionName;     // 可选固定选区显示名称（用于 HUD 轻提示）
    std::function<void(const cv::Mat&, const CaptureRegion&)> onImageCaptured; // 内存图像直达回调（无需落盘与污染剪贴板）
};

/// 截图结果
struct CaptureResult {
    bool success = false;
    std::string filePath;              // 文件保存路径（如有）
    CaptureRegion region;              // 实际截取区域
    int imageWidth = 0;
    int imageHeight = 0;
    std::string errorMessage;
};

/// 截图完成回调
using CaptureCallback = std::function<void(const CaptureResult& result)>;

/// 将 OpenCV Mat 以标准 PNG (32位透明通道) 与标准底向上 CF_DIB 双格式安全写入 Windows 剪贴板
bool copyMatToClipboard(const cv::Mat& image);

/// 生成带毫秒级唯一时间戳的截图保存默认文件名（格式：<prefix>_YYYYMMDD_HHMMSS_mmm.<ext>），
/// 统一服务于普通截图 Ctrl+S 另存为、长截图另存为与贴图另存为，杜绝连拍保存重名覆盖旧文件。
inline std::wstring buildTimestampedCaptureFileName(
    std::wstring_view prefix,
    std::wstring_view extension,
    const SYSTEMTIME* fixedLocalTime = nullptr) {
    SYSTEMTIME st{};
    if (fixedLocalTime) {
        st = *fixedLocalTime;
    } else {
        GetLocalTime(&st);
    }
    const std::wstring safePrefix = prefix.empty() ? std::wstring(L"Tools3000") : std::wstring(prefix);
    std::wstring safeExt(extension);
    while (!safeExt.empty() && safeExt.front() == L'.') {
        safeExt.erase(safeExt.begin());
    }
    if (safeExt.empty()) {
        safeExt = L"png";
    }
    wchar_t stamp[64]{};
    swprintf_s(stamp, L"%04u%02u%02u_%02u%02u%02u_%03u",
               st.wYear, st.wMonth, st.wDay,
               st.wHour, st.wMinute, st.wSecond,
               st.wMilliseconds);
    return safePrefix + L"_" + stamp + L"." + safeExt;
}

/// 解析用户配置的截图保存目录（有效目录存在时返回该目录，否则返回空路径交由系统对话框默认定位）
std::filesystem::path resolveConfiguredCaptureSaveDirectory();

class ScreenCapture {
public:
    bool copyToClipboard(const cv::Mat& image,
                         const std::wstring& filePath = L"",
                         const CaptureRegion* sourceRegion = nullptr,
                         int padX = 0,
                         int padY = 0,
                         const std::vector<uint8_t>* preEncodedPng = nullptr);
public:
    static ScreenCapture& instance();

    /// 初始化截图系统
    bool initialize(HINSTANCE hInstance);

    /// 关闭截图系统
    void shutdown();

    /// 开始截图流程（进入区域选择模式）
    void startCapture(const CaptureOptions& options = {});

    /// 快速全屏截图（跳过区域选择）
    CaptureResult captureFullScreen(const CaptureOptions& options = {});

    /// 截取指定窗口
    CaptureResult captureWindow(HWND hwnd, const CaptureOptions& options = {});

    /// 截取指定区域
    CaptureResult captureRegion(const CaptureRegion& region, const CaptureOptions& options = {});

    /// 统一快速保存/导出接口（空路径自动读取配置的截图保存目录或回退默认 Screenshots 目录，自动按需压印全局水印）
    std::string saveCapturedImage(const cv::Mat& image,
                                  ImageFormat format = ImageFormat::PNG,
                                  int quality = 90,
                                  const std::string& explicitPath = "",
                                  bool applyGlobalWatermark = true);

    /// 设置截图完成回调
    void setCallback(CaptureCallback callback) { m_callback = std::move(callback); }

    /// 是否正在截图
    bool isCapturing() const { return m_capturing.load(); }

private:
    ScreenCapture() = default;
    ScreenCapture(const ScreenCapture&) = delete;
    ScreenCapture& operator=(const ScreenCapture&) = delete;

    /// 统一屏幕捕获（优先硬件加速后端 DXGI / WGC，自动回退到 GDI BitBlt）
    std::unique_ptr<cv::Mat> captureScreen(const CaptureRegion& region);

    /// 使用 BitBlt 截取屏幕区域（兼容性方案）
    std::unique_ptr<cv::Mat> captureScreenBitBlt(const CaptureRegion& region);

    /// 将 cv::Mat 编码为指定格式的字节流
    std::vector<uint8_t> encodeImage(const cv::Mat& image, ImageFormat format, int quality);

    /// 将字节流复制到剪贴板
    

    /// 保存到文件
    std::string saveToFile(const std::vector<uint8_t>& data, const std::string& path,
                           ImageFormat format, bool flushToDisk = true);

    /// 生成自动保存路径
    std::string generateSavePath(ImageFormat format) const;

    /// 格式对应的文件扩展名
    static std::string formatExtension(ImageFormat format);

    /// 统一完成长截图最终交付（剪贴板复制、自动落盘、历史记录、贴图或另存为对话框）
    void finishScrollCaptureDelivery(const cv::Mat& finalImage, int finishActionCode, int frameCount);

    CaptureCallback m_callback;
    std::atomic<bool> m_capturing{false};
    HINSTANCE m_hInstance = nullptr;
    CaptureOptions m_activeOptions;
    std::jthread m_ocrWorker;
    std::atomic<bool> m_ocrRunning{false};
    std::atomic<uint64_t> m_ocrGeneration{0};
};

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_SCREENCAPTURE_H
