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

#include "core/utils/ReapableThreadSlot.h"
#include "core/utils/WinUtils.h"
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
    std::string filenameTemplate = "Tools3000_{datetime}"; // 自定义自动保存文件名模板
    std::string afterSelectionAction = "toolbar";          // 选区松手即时动作: toolbar(停工具栏) | copy(立即复制并退出) | pin(立即贴图) | ocr(立即识字) | translate(立即翻译)
    std::string elementDetectGranularity = "standard";     // 智能元素吸附默认粒度: standard(标准区块，默认跳过碎小控件) | fine(精细控件，停在最细叶节点)
    bool suppressFirstRunGuide = false;                    // 快捷直达模式（Quick Pin/Copy/OCR/Translate 等）抑制首次截图引导胶囊
    bool autoConfirmOnRelease = false;                     // 显式允许自定义图像回调（如框选动作流）在松手时直达确认（默认 false，保持传统回调停工具栏；按住 Alt 仍可停工具栏微调）
    int captureDelaySeconds = 3;       // 延时静态截图默认倒计时秒数 (1~30s)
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

/// 采集到的前台窗口来源元数据（自动跳过 Tools3000 自身窗口与系统壳层）
struct ForegroundWindowMeta {
    std::string appName;      // 进程名（例如 "Code.exe"）
    std::string windowTitle;  // 窗口标题（例如 "main.cpp - Visual Studio Code"）
};

namespace detail {
inline bool isIgnorableSourceWindowClass(const wchar_t* cls) noexcept {
    if (!cls || cls[0] == L'\0') return false;
    return _wcsicmp(cls, L"Shell_TrayWnd") == 0 ||
           _wcsicmp(cls, L"Shell_SecondaryTrayWnd") == 0 ||
           _wcsicmp(cls, L"NotifyIconOverflowWindow") == 0 ||
           _wcsicmp(cls, L"Progman") == 0 ||
           _wcsicmp(cls, L"WorkerW") == 0 ||
           _wcsicmp(cls, L"Windows.UI.Core.CoreWindow") == 0 ||
           _wcsicmp(cls, L"Tools3000_CaptureOverlay") == 0 ||
           _wcsicmp(cls, L"Tools3000_DelayedCaptureCountdown") == 0;
}

inline std::wstring queryProcessImageFileName(DWORD pid) {
    if (pid == 0) return {};
    HANDLE hProc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
    if (!hProc) return {};
    std::wstring buf(1024, L'\0');
    DWORD len = static_cast<DWORD>(buf.size());
    std::wstring result;
    if (QueryFullProcessImageNameW(hProc, 0, buf.data(), &len) && len > 0) {
        buf.resize(len);
        const size_t slash = buf.find_last_of(L"\\/");
        result = (slash != std::wstring::npos) ? buf.substr(slash + 1) : buf;
    }
    CloseHandle(hProc);
    return result;
}

inline bool isValidSourceCandidateWindow(HWND hwnd, DWORD selfPid, bool allowDesktopFallback) noexcept {
    if (!hwnd || !IsWindow(hwnd) || !IsWindowVisible(hwnd) || IsIconic(hwnd)) {
        return false;
    }
    if (hwnd == GetDesktopWindow() || hwnd == GetShellWindow()) {
        return false;
    }
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    if (pid == 0 || pid == selfPid) {
        return false;
    }
    wchar_t cls[128]{};
    const int clsLen = GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls)));
    if (!allowDesktopFallback && clsLen > 0 && isIgnorableSourceWindowClass(cls)) {
        return false;
    }
    return true;
}
}  // namespace detail

/// 采集指定窗口或当前前台非 Tools3000 顶层窗口的进程名与窗口标题（header-only 供 capture_objects / 单测共享，避免跨库反向依赖）
inline ForegroundWindowMeta queryCaptureSourceWindowMeta(HWND preferredHwnd = nullptr) {
    ForegroundWindowMeta meta;
    const DWORD selfPid = GetCurrentProcessId();

    HWND target = nullptr;
    if (preferredHwnd) {
        HWND root = GetAncestor(preferredHwnd, GA_ROOT);
        if (detail::isValidSourceCandidateWindow(root ? root : preferredHwnd, selfPid, false)) {
            target = root ? root : preferredHwnd;
        }
    }
    if (!target) {
        HWND fg = GetForegroundWindow();
        if (fg) {
            HWND root = GetAncestor(fg, GA_ROOT);
            if (detail::isValidSourceCandidateWindow(root ? root : fg, selfPid, false)) {
                target = root ? root : fg;
            }
        }
    }
    if (!target) {
        HWND cur = GetTopWindow(nullptr);
        int scanned = 0;
        while (cur && scanned < 256) {
            ++scanned;
            if (detail::isValidSourceCandidateWindow(cur, selfPid, false)) {
                const LONG_PTR exStyle = GetWindowLongPtrW(cur, GWL_EXSTYLE);
                const bool isToolWin = (exStyle & WS_EX_TOOLWINDOW) != 0 && (exStyle & WS_EX_APPWINDOW) == 0;
                if (!isToolWin) {
                    RECT rc{};
                    if (GetWindowRect(cur, &rc) && (rc.right - rc.left) >= 64 && (rc.bottom - rc.top) >= 48) {
                        target = cur;
                        break;
                    }
                }
            }
            cur = GetWindow(cur, GW_HWNDNEXT);
        }
    }
    if (!target) {
        return meta;
    }

    DWORD pid = 0;
    GetWindowThreadProcessId(target, &pid);
    std::wstring exeName = detail::queryProcessImageFileName(pid);

    if (_wcsicmp(exeName.c_str(), L"ApplicationFrameHost.exe") == 0) {
        struct UwpChildCtx {
            DWORD hostPid = 0;
            DWORD selfPid = 0;
            DWORD foundPid = 0;
        } ctx{pid, selfPid, 0};
        EnumChildWindows(
            target,
            [](HWND child, LPARAM lp) -> BOOL {
                auto* c = reinterpret_cast<UwpChildCtx*>(lp);
                DWORD cpid = 0;
                GetWindowThreadProcessId(child, &cpid);
                if (cpid != 0 && cpid != c->hostPid && cpid != c->selfPid) {
                    c->foundPid = cpid;
                    return FALSE;
                }
                return TRUE;
            },
            reinterpret_cast<LPARAM>(&ctx));
        if (ctx.foundPid != 0) {
            const std::wstring uwpExe = detail::queryProcessImageFileName(ctx.foundPid);
            if (!uwpExe.empty()) {
                exeName = uwpExe;
            }
        }
    }

    wchar_t titleBuf[512]{};
    const int titleLen = GetWindowTextW(target, titleBuf, static_cast<int>(std::size(titleBuf)));
    std::wstring titleW = (titleLen > 0) ? std::wstring(titleBuf, static_cast<size_t>(titleLen)) : std::wstring{};

    meta.appName = tools3000::core::WinUtils::wstringToUtf8(exeName);
    meta.windowTitle = tools3000::core::WinUtils::wstringToUtf8(titleW);
    return meta;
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
                         const std::vector<uint8_t>* preEncodedPng = nullptr,
                         const std::string& replaceBaseGroupKey = {},
                         bool replaceSameGroup = true);

    /// 剪贴板写入遭遇外部进程短暂死锁时，挂接有界非破坏性后台重试（仅在序列号未变时静默补写）
    void scheduleClipboardCopyRetry(const cv::Mat& image,
                                    const std::wstring& filePath,
                                    const CaptureRegion* sourceRegion,
                                    int padX,
                                    int padY,
                                    std::vector<uint8_t> preEncodedPng,
                                    bool recordedHistory,
                                    bool emitSuccessToast,
                                    const std::string& replaceBaseGroupKey = {},
                                    bool replaceSameGroup = true);
public:
    static ScreenCapture& instance();

    /// 初始化截图系统
    bool initialize(HINSTANCE hInstance);

    /// 关闭截图系统
    void shutdown();

    /// 开始截图流程（进入区域选择模式）
    void startCapture(const CaptureOptions& options = {});

    /// 启动延时静态截图（独立不抢焦圆形倒计时浮层，归零后立即冻屏拉起截图选区）
    void startDelayedCapture(int delaySeconds = 3);

    /// 启动带自定义选项的延时静态截图
    void startDelayedCapture(const CaptureOptions& options, int delaySeconds);

    /// 取消当前进行中的延时截图倒计时
    void cancelDelayedCapture();

    /// 是否正在延时截图倒计时中
    bool isDelayedCaptureActive() const noexcept;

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
    struct DelayedCaptureController;

    ScreenCapture();
    ~ScreenCapture();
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

    /// 生成自动保存路径（接入自定义文件名模板与重名防覆写保护）
    std::string generateSavePath(ImageFormat format,
                                 const std::string& sourceApp = "",
                                 const std::string& windowTitle = "",
                                 int width = 0,
                                 int height = 0) const;

    /// 格式对应的文件扩展名
    static std::string formatExtension(ImageFormat format);

    /// 统一完成长截图最终交付（剪贴板复制、自动落盘、历史记录、贴图或另存为对话框）
    void finishScrollCaptureDelivery(const cv::Mat& finalImage, int finishActionCode, int frameCount);

    /// 统一对任意捕获图像执行 OCR 识别并按用户配置呈现结果（截图选区与长截图共用单一事实源）
    void runOcrOnCapturedImage(const CaptureRegion& region, const cv::Mat& cropped);

    CaptureCallback m_callback;
    std::atomic<bool> m_capturing{false};
    std::atomic<bool> m_delayedCaptureActive{false};
    std::atomic<uint64_t> m_delayedCaptureGen{0};
    HINSTANCE m_hInstance = nullptr;
    CaptureOptions m_activeOptions;
    std::unique_ptr<DelayedCaptureController> m_delayedController;
    tools3000::core::ReapableThreadSlot m_ocrWorker;
    std::atomic<bool> m_ocrRunning{false};
    std::atomic<uint64_t> m_ocrGeneration{0};
    tools3000::core::ReapableThreadSlot m_clipboardRetryWorker;
    std::atomic<uint64_t> m_clipboardRetryGen{0};
};

}  // namespace tools3000::capture

#endif  // TOOLS3000_CAPTURE_SCREENCAPTURE_H
