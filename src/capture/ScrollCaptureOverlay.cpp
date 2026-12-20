#include "ScrollCaptureOverlay.h"
#include "capture/CaptureHudPalette.h"
#include "capture/FloatingGlassBar.h"
#include "capture/ScrollCapture.h"
#include "capture/ShortcutHintOverlay.h"
#include "core/config/ConfigManager.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DxgiMemoryTrim.h"
#include "core/utils/WinCallbackGuard.h"
#include "core/utils/WinUtils.h"
#include <dwmapi.h>
#include <opencv2/imgproc.hpp>
#include <windowsx.h>
#include <algorithm>
#include <cmath>
#include <cwchar>

#pragma comment(lib, "d2d1.lib")
#pragma comment(lib, "dwrite.lib")

namespace tools3000::capture {

namespace {

constexpr const wchar_t* kOverlayClassName  = L"Tools3000_ScrollCaptureOverlay";
constexpr const wchar_t* kControlClassName  = L"Tools3000_ScrollCaptureControlBar";
constexpr const wchar_t* kDockClassName     = L"Tools3000_ScrollCaptureDock";
constexpr const wchar_t* kCutLoupeClassName = L"Tools3000_ScrollCutLoupe";

constexpr UINT_PTR kTimerIdDockAutoScroll = 2;
constexpr UINT kDockAutoScrollIntervalMs  = 16;

constexpr int kHotkeyIdTogglePause     = ScrollCaptureHotkeyIds::kTogglePause;
constexpr int kHotkeyIdConfirm         = ScrollCaptureHotkeyIds::kConfirm;
constexpr int kHotkeyIdPin             = ScrollCaptureHotkeyIds::kPin;
constexpr int kHotkeyIdSaveAs          = ScrollCaptureHotkeyIds::kSaveAs;
constexpr int kHotkeyIdCancel          = ScrollCaptureHotkeyIds::kCancel;
constexpr int kHotkeyIdCopy            = ScrollCaptureHotkeyIds::kCopy;
constexpr int kHotkeyIdUndoLastSegment = ScrollCaptureHotkeyIds::kUndoLastSegment;

// 长截图运行期瞬态低级鼠标滚轮观察钩子：0 锁、0 分配、恒放行 CallNextHookEx，
// 仅在检测到用户真实物理滚轮（非引擎自发 SendInput）时原子交棒至手动补截态，杜绝人机滚轮叠撞。
LRESULT CALLBACK scrollCaptureWheelHookProc(int nCode, WPARAM wParam, LPARAM lParam) {
    if (nCode == HC_ACTION && wParam == WM_MOUSEWHEEL && lParam != 0) {
        const auto* ms = reinterpret_cast<const MSLLHOOKSTRUCT*>(lParam);
        const bool isInjected = (ms->flags & LLMHF_INJECTED) != 0;
        if (!isInjected && ms->dwExtraInfo != kScrollCaptureWheelExtraTag) {
            // 光标位于侧边胶片舱内时，滚轮仅用于翻阅全景预览，绝不中断或错交棒底层页面自动滚动
            if (!ScrollCaptureOverlay::instance().isPointInDockWindow(ms->pt)) {
                ScrollCapture::instance().notifyUserManualWheelInput();
            }
        }
    }
    return CallNextHookEx(nullptr, nCode, wParam, lParam);
}
// 长截图方向键/翻页键无侵入观察钩子：0 锁、恒放行，按下方向键立即交棒手动抓帧 (#377-3)
LRESULT CALLBACK scrollCaptureNavKeyHookProc(int nCode, WPARAM wParam, LPARAM lParam) {
    if (nCode == HC_ACTION && (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN) && lParam != 0) {
        const DWORD vk = reinterpret_cast<const KBDLLHOOKSTRUCT*>(lParam)->vkCode;
        if (vk == VK_DOWN || vk == VK_UP || vk == VK_LEFT || vk == VK_RIGHT || vk == VK_NEXT || vk == VK_PRIOR)
            ScrollCapture::instance().notifyUserManualWheelInput();
    }
    return CallNextHookEx(nullptr, nCode, wParam, lParam);
}

float scrollOverlayDpiScale(const RECT& rect) {
    POINT center{(rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2};
    return tools3000::core::WinUtils::getUiScaleAtPoint(center);
}

bool rectsOverlap(const RECT& a, const RECT& b, int pad = 0) {
    return (a.left - pad < b.right) && (a.right + pad > b.left) &&
           (a.top - pad < b.bottom) && (a.bottom + pad > b.top);
}

// 纯矢量绘制控制栏按钮图标（严禁任何 Unicode Emoji）
void drawControlVectorIcon(ID2D1RenderTarget* rt, ID2D1Factory* factory,
                           ID2D1StrokeStyle* roundStroke,
                           int btnIndex, bool isPausedState,
                           const D2D1_RECT_F& iconBox, ID2D1Brush* brush, float dpiScale) {
    const float cx = (iconBox.left + iconBox.right) * 0.5f;
    const float cy = (iconBox.top + iconBox.bottom) * 0.5f;
    const float r = (iconBox.right - iconBox.left) * 0.42f;
    const float stroke = std::max(1.5f, 1.65f * dpiScale);

    switch (btnIndex) {
        case 0: { // TogglePause: 运行时显示双竖线暂停，暂停/驻留时显示实心播放三角
            if (!isPausedState) {
                const float barW = std::max(2.0f, 2.4f * dpiScale);
                const float gap = 2.6f * dpiScale;
                const float h = r * 1.55f;
                rt->FillRoundedRectangle(
                    D2D1::RoundedRect(D2D1::RectF(cx - gap - barW, cy - h * 0.5f, cx - gap, cy + h * 0.5f),
                                      1.0f * dpiScale, 1.0f * dpiScale), brush);
                rt->FillRoundedRectangle(
                    D2D1::RoundedRect(D2D1::RectF(cx + gap, cy - h * 0.5f, cx + gap + barW, cy + h * 0.5f),
                                      1.0f * dpiScale, 1.0f * dpiScale), brush);
            } else {
                Microsoft::WRL::ComPtr<ID2D1PathGeometry> geo;
                if (factory && SUCCEEDED(factory->CreatePathGeometry(&geo))) {
                    Microsoft::WRL::ComPtr<ID2D1GeometrySink> sink;
                    if (SUCCEEDED(geo->Open(&sink))) {
                        sink->BeginFigure(D2D1::Point2F(cx - r * 0.55f, cy - r * 0.82f), D2D1_FIGURE_BEGIN_FILLED);
                        sink->AddLine(D2D1::Point2F(cx + r * 0.85f, cy));
                        sink->AddLine(D2D1::Point2F(cx - r * 0.55f, cy + r * 0.82f));
                        sink->EndFigure(D2D1_FIGURE_END_CLOSED);
                        sink->Close();
                        rt->FillGeometry(geo.Get(), brush);
                    }
                }
            }
            break;
        }
        case 1: { // Pin (图钉矢量)
            rt->DrawLine(D2D1::Point2F(cx - r * 0.65f, cy - r * 0.75f),
                         D2D1::Point2F(cx + r * 0.65f, cy - r * 0.75f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx - r * 0.42f, cy - r * 0.75f),
                         D2D1::Point2F(cx - r * 0.58f, cy + r * 0.12f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx + r * 0.42f, cy - r * 0.75f),
                         D2D1::Point2F(cx + r * 0.58f, cy + r * 0.12f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx - r * 0.80f, cy + r * 0.12f),
                         D2D1::Point2F(cx + r * 0.80f, cy + r * 0.12f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx, cy + r * 0.12f),
                         D2D1::Point2F(cx, cy + r * 0.92f), brush, stroke, roundStroke);
            break;
        }
        case 2: { // SaveAs (下载归档矢量)
            rt->DrawLine(D2D1::Point2F(cx, cy - r * 0.82f),
                         D2D1::Point2F(cx, cy + r * 0.30f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx - r * 0.48f, cy - r * 0.15f),
                         D2D1::Point2F(cx, cy + r * 0.34f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx + r * 0.48f, cy - r * 0.15f),
                         D2D1::Point2F(cx, cy + r * 0.34f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx - r * 0.82f, cy + r * 0.52f),
                         D2D1::Point2F(cx - r * 0.82f, cy + r * 0.82f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx - r * 0.82f, cy + r * 0.82f),
                         D2D1::Point2F(cx + r * 0.82f, cy + r * 0.82f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx + r * 0.82f, cy + r * 0.82f),
                         D2D1::Point2F(cx + r * 0.82f, cy + r * 0.52f), brush, stroke, roundStroke);
            break;
        }
        case 3: { // Cancel (关闭交叉线)
            const float d = r * 0.65f;
            rt->DrawLine(D2D1::Point2F(cx - d, cy - d), D2D1::Point2F(cx + d, cy + d), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx + d, cy - d), D2D1::Point2F(cx - d, cy + d), brush, stroke, roundStroke);
            break;
        }
        case 4: { // Confirm (完成对勾)
            rt->DrawLine(D2D1::Point2F(cx - r * 0.72f, cy + r * 0.05f),
                         D2D1::Point2F(cx - r * 0.18f, cy + r * 0.62f), brush, stroke * 1.15f, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx - r * 0.18f, cy + r * 0.62f),
                         D2D1::Point2F(cx + r * 0.78f, cy - r * 0.58f), brush, stroke * 1.15f, roundStroke);
            break;
        }
        default:
            break;
    }
}

// 锤子胶片舱底部 4 枚精工矢量图标（0=Copy, 1=Pin, 2=Save, 3=Annotate；100% 纯 Direct2D 矢量，0 Emoji）
void drawDockActionVectorIcon(ID2D1RenderTarget* rt, ID2D1StrokeStyle* roundStroke,
                              int actionIdx, const D2D1_RECT_F& box, ID2D1Brush* brush, float dpiScale) {
    const float cx = (box.left + box.right) * 0.5f;
    const float cy = (box.top + box.bottom) * 0.5f;
    const float r = (box.right - box.left) * 0.42f;
    const float stroke = (std::max)(1.45f, 1.55f * dpiScale);

    switch (actionIdx) {
        case 0: { // Copy: 双层错位圆角卡片
            const D2D1_ROUNDED_RECT front = D2D1::RoundedRect(
                D2D1::RectF(cx - r * 0.35f, cy - r * 0.35f, cx + r * 0.85f, cy + r * 0.85f),
                1.6f * dpiScale, 1.6f * dpiScale);
            rt->DrawRoundedRectangle(front, brush, stroke);
            rt->DrawLine(D2D1::Point2F(cx - r * 0.85f, cy + r * 0.35f),
                         D2D1::Point2F(cx - r * 0.85f, cy - r * 0.85f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx - r * 0.85f, cy - r * 0.85f),
                         D2D1::Point2F(cx + r * 0.35f, cy - r * 0.85f), brush, stroke, roundStroke);
            break;
        }
        case 1: { // Pin: 图钉
            rt->DrawLine(D2D1::Point2F(cx - r * 0.62f, cy - r * 0.72f),
                         D2D1::Point2F(cx + r * 0.62f, cy - r * 0.72f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx - r * 0.40f, cy - r * 0.72f),
                         D2D1::Point2F(cx - r * 0.54f, cy + r * 0.10f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx + r * 0.40f, cy - r * 0.72f),
                         D2D1::Point2F(cx + r * 0.54f, cy + r * 0.10f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx - r * 0.76f, cy + r * 0.10f),
                         D2D1::Point2F(cx + r * 0.76f, cy + r * 0.10f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx, cy + r * 0.10f),
                         D2D1::Point2F(cx, cy + r * 0.88f), brush, stroke, roundStroke);
            break;
        }
        case 2: { // Save: 下载托盘
            rt->DrawLine(D2D1::Point2F(cx, cy - r * 0.80f),
                         D2D1::Point2F(cx, cy + r * 0.28f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx - r * 0.46f, cy - r * 0.14f),
                         D2D1::Point2F(cx, cy + r * 0.32f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx + r * 0.46f, cy - r * 0.14f),
                         D2D1::Point2F(cx, cy + r * 0.32f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx - r * 0.78f, cy + r * 0.50f),
                         D2D1::Point2F(cx - r * 0.78f, cy + r * 0.80f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx - r * 0.78f, cy + r * 0.80f),
                         D2D1::Point2F(cx + r * 0.78f, cy + r * 0.80f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx + r * 0.78f, cy + r * 0.50f),
                         D2D1::Point2F(cx + r * 0.78f, cy + r * 0.80f), brush, stroke, roundStroke);
            break;
        }
        case 3: { // Annotate: 斜向精工钢笔/标注笔
            rt->DrawLine(D2D1::Point2F(cx - r * 0.78f, cy + r * 0.78f),
                         D2D1::Point2F(cx + r * 0.58f, cy - r * 0.58f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx + r * 0.25f, cy - r * 0.78f),
                         D2D1::Point2F(cx + r * 0.78f, cy - r * 0.25f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx - r * 0.78f, cy + r * 0.78f),
                         D2D1::Point2F(cx - r * 0.24f, cy + r * 0.78f), brush, stroke, roundStroke);
            rt->DrawLine(D2D1::Point2F(cx - r * 0.78f, cy + r * 0.78f),
                         D2D1::Point2F(cx - r * 0.78f, cy + r * 0.24f), brush, stroke, roundStroke);
            break;
        }
        default:
            break;
    }
}

// 绘制极简矢量剪刀图标（用于胶片舱外凸裁切抓手，100% 纯 Direct2D 矢量，0 Emoji）
void drawMiniScissorsIcon(ID2D1RenderTarget* rt, ID2D1StrokeStyle* roundStroke,
                          float cx, float cy, float size, ID2D1Brush* brush, float dpiScale) {
    const float r = size * 0.24f;
    const float sw = (std::max)(1.15f, 1.25f * dpiScale);
    const float ringX = cx - size * 0.28f;
    rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(ringX, cy - size * 0.23f), r, r), brush, sw);
    rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(ringX, cy + size * 0.23f), r, r), brush, sw);
    rt->DrawLine(D2D1::Point2F(ringX + r * 0.7f, cy - size * 0.16f),
                 D2D1::Point2F(cx + size * 0.42f, cy + size * 0.24f), brush, sw, roundStroke);
    rt->DrawLine(D2D1::Point2F(ringX + r * 0.7f, cy + size * 0.16f),
                 D2D1::Point2F(cx + size * 0.42f, cy - size * 0.24f), brush, sw, roundStroke);
}

// 绘制极简矢量撤回上帧图标（逆时针弯箭，100% 纯 Direct2D 矢量，0 Emoji）
void drawMiniUndoIcon(ID2D1RenderTarget* rt, ID2D1StrokeStyle* roundStroke,
                      const D2D1_RECT_F& box, ID2D1Brush* brush, float dpiScale) {
    const float cx = (box.left + box.right) * 0.5f;
    const float cy = (box.top + box.bottom) * 0.5f;
    const float r = (std::min)(box.right - box.left, box.bottom - box.top) * 0.30f;
    const float sw = (std::max)(1.35f, 1.45f * dpiScale);
    const D2D1_POINT_2F tip{cx - r * 1.05f, cy - r * 0.25f};
    rt->DrawLine(tip, D2D1::Point2F(tip.x + r * 0.58f, tip.y - r * 0.58f), brush, sw, roundStroke);
    rt->DrawLine(tip, D2D1::Point2F(tip.x + r * 0.58f, tip.y + r * 0.52f), brush, sw, roundStroke);
    rt->DrawLine(tip, D2D1::Point2F(cx + r * 0.45f, tip.y), brush, sw, roundStroke);
    rt->DrawLine(D2D1::Point2F(cx + r * 0.45f, tip.y),
                 D2D1::Point2F(cx + r * 0.92f, cy + r * 0.28f), brush, sw, roundStroke);
    rt->DrawLine(D2D1::Point2F(cx + r * 0.92f, cy + r * 0.28f),
                 D2D1::Point2F(cx + r * 0.38f, cy + r * 0.82f), brush, sw, roundStroke);
    rt->DrawLine(D2D1::Point2F(cx + r * 0.38f, cy + r * 0.82f),
                 D2D1::Point2F(cx - r * 0.35f, cy + r * 0.82f), brush, sw, roundStroke);
}

// 绘制极简矢量向上/向下箭头（用于越界吸顶/吸底回跳微胶囊）
void drawMiniVerticalArrowIcon(ID2D1RenderTarget* rt, ID2D1StrokeStyle* roundStroke,
                               float cx, float cy, float size, bool pointUp, ID2D1Brush* brush, float dpiScale) {
    const float sw = (std::max)(1.35f, 1.45f * dpiScale);
    const float halfH = size * 0.38f;
    const float wing = size * 0.28f;
    const float tipY = pointUp ? (cy - halfH) : (cy + halfH);
    const float tailY = pointUp ? (cy + halfH) : (cy - halfH);
    const float wingY = pointUp ? (tipY + wing) : (tipY - wing);
    rt->DrawLine(D2D1::Point2F(cx, tailY), D2D1::Point2F(cx, tipY), brush, sw, roundStroke);
    rt->DrawLine(D2D1::Point2F(cx - wing, wingY), D2D1::Point2F(cx, tipY), brush, sw, roundStroke);
    rt->DrawLine(D2D1::Point2F(cx + wing, wingY), D2D1::Point2F(cx, tipY), brush, sw, roundStroke);
}

// 超宽长图 1:1 高清裁切放大带：按切片水平梯度能量寻找文字最密集的内容窗口，避免大面积留白抓空
int pickHighInformationHorizOffset(const cv::Mat& sliceBgra, int windowW) noexcept {
    if (sliceBgra.empty() || windowW <= 0 || sliceBgra.cols <= windowW) {
        return 0;
    }
    const int cols = sliceBgra.cols;
    const int rows = sliceBgra.rows;
    constexpr int kBins = 32;
    std::array<double, kBins> binEnergy{};
    const int rowStep = (std::max)(1, rows / 24);
    const int colStep = (std::max)(1, cols / 256);

    for (int y = 0; y < rows; y += rowStep) {
        const auto* ptr = sliceBgra.ptr<cv::Vec4b>(y);
        for (int x = colStep; x < cols; x += colStep) {
            const auto& c = ptr[x];
            const auto& p = ptr[x - colStep];
            const int diff = std::abs(static_cast<int>(c[0]) - static_cast<int>(p[0])) +
                             std::abs(static_cast<int>(c[1]) - static_cast<int>(p[1])) +
                             std::abs(static_cast<int>(c[2]) - static_cast<int>(p[2]));
            const int b = std::clamp((x * kBins) / cols, 0, kBins - 1);
            binEnergy[static_cast<std::size_t>(b)] += static_cast<double>(diff);
        }
    }

    const int winBins = std::clamp(static_cast<int>(std::lround(static_cast<double>(windowW) * kBins / cols)), 1, kBins);
    double bestScore = -1.0;
    int bestStartBin = (kBins - winBins) / 2;
    const double centerBin = static_cast<double>(kBins - winBins) * 0.5;
    for (int start = 0; start <= kBins - winBins; ++start) {
        double sum = 0.0;
        for (int k = 0; k < winBins; ++k) {
            sum += binEnergy[static_cast<std::size_t>(start + k)];
        }
        const double centerBias = 1.0 - 0.08 * (std::fabs(static_cast<double>(start) - centerBin) / (std::max)(1.0, centerBin + 1.0));
        const double score = sum * centerBias;
        if (score > bestScore) {
            bestScore = score;
            bestStartBin = start;
        }
    }
    if (bestScore <= 10.0) {
        return (cols - windowW) / 2;
    }
    return std::clamp((bestStartBin * cols) / kBins, 0, cols - windowW);
}

}  // namespace

bool ScrollCaptureOverlay::initialize() {
    HINSTANCE hInst = GetModuleHandleW(nullptr);

    if (!m_hwnd) {
        WNDCLASSEXW wcex = {sizeof(WNDCLASSEXW)};
        wcex.style = CS_HREDRAW | CS_VREDRAW;
        wcex.lpfnWndProc = wndProc;
        wcex.hInstance = hInst;
        wcex.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        wcex.lpszClassName = kOverlayClassName;
        RegisterClassExW(&wcex);

        const int screenX = GetSystemMetrics(SM_XVIRTUALSCREEN);
        const int screenY = GetSystemMetrics(SM_YVIRTUALSCREEN);
        const int screenW = (std::max)(1, GetSystemMetrics(SM_CXVIRTUALSCREEN) - 1);
        const int screenH = (std::max)(1, GetSystemMetrics(SM_CYVIRTUALSCREEN) - 1);

        m_hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            kOverlayClassName,
            L"Scroll Capture Overlay",
            WS_POPUP,
            screenX, screenY, screenW, screenH,
            nullptr, nullptr, hInst, nullptr);
        if (!m_hwnd) return false;

        SetPropW(m_hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
        // 遵循全局 Zero WDA_EXCLUDEFROMCAPTURE 契约 (WDA_NONE)，支持用户随时外部截图；
        // 防自污染通过外扩边框与多级选区外侧几何停靠实现
        tools3000::core::WinUtils::allowWindowCapture(m_hwnd);
    }

    if (!m_controlHwnd) {
        WNDCLASSEXW ctrlClass = {sizeof(WNDCLASSEXW)};
        ctrlClass.style = CS_HREDRAW | CS_VREDRAW;
        ctrlClass.lpfnWndProc = controlWndProc;
        ctrlClass.hInstance = hInst;
        ctrlClass.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        ctrlClass.lpszClassName = kControlClassName;
        RegisterClassExW(&ctrlClass);

        m_controlHwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            kControlClassName,
            L"Scroll Capture Controls",
            WS_POPUP,
            0, 0, 1, 1,
            nullptr, nullptr, hInst, nullptr);
        if (!m_controlHwnd) return false;

        SetPropW(m_controlHwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
        // 严禁对可交互悬浮控制台调用带 WS_EX_TRANSPARENT 的 applyTaskbarSafeOverlayStyle，
        // 否则整个控制栏会 100% 鼠标事件穿透导致点击「完成/暂停/贴图/保存/取消」全部失效。
        {
            LONG_PTR exStyle = GetWindowLongPtrW(m_controlHwnd, GWL_EXSTYLE);
            constexpr LONG_PTR interactiveRequired =
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            exStyle = (exStyle | interactiveRequired) &
                      ~static_cast<LONG_PTR>(WS_EX_TRANSPARENT | WS_EX_APPWINDOW);
            SetWindowLongPtrW(m_controlHwnd, GWL_EXSTYLE, exStyle);
            const BOOL disableTransitions = TRUE;
            DwmSetWindowAttribute(m_controlHwnd, DWMWA_TRANSITIONS_FORCEDISABLED,
                                  &disableTransitions, sizeof(disableTransitions));
        }
        // 采用与 RecordingIndicator 主条同构的 LWA_ALPHA + ID2D1HwndRenderTarget + UniversalRoundedCorners + WDA_EXCLUDEFROMCAPTURE：
        // 在 Windows 10/11 下对用户肉眼 100% 清晰可见可点击，同时在 DWM 硬件层对全屏/最大化选区长截图抓帧 100% 自动隐形剔除！
        SetLayeredWindowAttributes(m_controlHwnd, 0, 250, LWA_ALPHA);
        m_controlCaptureExcluded = tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_controlHwnd, true);
    }

    if (!m_dockHwnd) {
        WNDCLASSEXW dockClass = {sizeof(WNDCLASSEXW)};
        dockClass.style = CS_HREDRAW | CS_VREDRAW;
        dockClass.lpfnWndProc = dockWndProc;
        dockClass.hInstance = hInst;
        dockClass.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        dockClass.lpszClassName = kDockClassName;
        RegisterClassExW(&dockClass);

        m_dockHwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            kDockClassName,
            L"Scroll Capture Filmstrip Dock",
            WS_POPUP,
            0, 0, 1, 1,
            nullptr, nullptr, hInst, nullptr);
        if (!m_dockHwnd) return false;

        SetPropW(m_dockHwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
        {
            LONG_PTR exStyle = GetWindowLongPtrW(m_dockHwnd, GWL_EXSTYLE);
            constexpr LONG_PTR interactiveRequired =
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            exStyle = (exStyle | interactiveRequired) &
                      ~static_cast<LONG_PTR>(WS_EX_TRANSPARENT | WS_EX_APPWINDOW);
            SetWindowLongPtrW(m_dockHwnd, GWL_EXSTYLE, exStyle);
            const BOOL disableTransitions = TRUE;
            DwmSetWindowAttribute(m_dockHwnd, DWMWA_TRANSITIONS_FORCEDISABLED,
                                  &disableTransitions, sizeof(disableTransitions));
        }
        SetLayeredWindowAttributes(m_dockHwnd, 0, 250, LWA_ALPHA);
        m_dockCaptureExcluded = tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_dockHwnd, true);
    }

    if (!createResources()) return false;
    return true;
}

void ScrollCaptureOverlay::applyTransientOverlayShield(bool active) {
    // 严格遵守全局 WDA_NONE 策略，仅在长截图启动时收起可能遮挡选区的瞬态提示浮层
    if (!active) return;
    if (HWND toastHwnd = FindWindowW(L"Tools3000_ToastOverlay", nullptr)) {
        if (IsWindowVisible(toastHwnd)) {
            SendMessageW(toastHwnd, WM_APP + 0x31, 0, 0);
            ShowWindow(toastHwnd, SW_HIDE);
        }
        tools3000::core::WinUtils::allowWindowCapture(toastHwnd);
    }
    if (HWND keycastHwnd = FindWindowW(L"Tools3000_KeycastOverlay", nullptr)) {
        tools3000::core::WinUtils::allowWindowCapture(keycastHwnd);
    }
    if (HWND hintHwnd = FindWindowW(L"Tools3000_ShortcutHintOverlay", nullptr)) {
        if (IsWindowVisible(hintHwnd)) {
            ShortcutHintOverlay::instance().hide();
        }
        tools3000::core::WinUtils::allowWindowCapture(hintHwnd);
    }
}

void ScrollCaptureOverlay::syncPauseHotkeyWithRuntimeState() {
    if (!m_hotkeysRegistered) return;
    auto& kh = tools3000::core::KeyboardHook::instance();
    const auto state = ScrollCapture::instance().runtimeState();
    const bool wantSpacePause = !ScrollCapture::instance().isRunning() ||
                                state == ScrollRuntimeState::Idle ||
                                (!ScrollCapture::instance().isPanCapture() &&
                                 state == ScrollRuntimeState::AutoScrolling);
    const auto& key = bindings::get("long.pause");
    if (wantSpacePause && !m_spaceHotkeyRegistered && key.isBound()) {
        kh.registerHookHotkey(kHotkeyIdTogglePause, {static_cast<core::ModKey>(key.toWin32ModMask()),static_cast<UINT>(key.vk)},
                              "ScrollCapture.TogglePause", []() {
                                  if (ScrollCapture::instance().isRunning()) {
                                      ScrollCapture::instance().pause();
                                      ScrollCaptureOverlay::instance().syncPauseHotkeyWithRuntimeState();
                                      ScrollCaptureOverlay::instance().renderControlBar();
                                  }
                              }, /*highPriority=*/true);
        m_spaceHotkeyRegistered = true;
    } else if (!wantSpacePause && m_spaceHotkeyRegistered) {
        kh.unregisterHookHotkey(kHotkeyIdTogglePause);
        m_spaceHotkeyRegistered = false;
    }
}

void ScrollCaptureOverlay::registerTransientHotkeys() {
    if (m_hotkeysRegistered) return;
    auto& kh = tools3000::core::KeyboardHook::instance();
    kh.install();

    const auto specs = transientHotkeySpecs(true);
    for (const auto& spec : specs) {
        const tools3000::core::HotkeyDef def{
            static_cast<tools3000::core::ModKey>(spec.modifiers),
            spec.vk
        };
        if (spec.isTogglePause) {
            kh.registerHookHotkey(spec.id, def, spec.name, []() {
                if (ScrollCapture::instance().isRunning()) {
                    ScrollCapture::instance().pause();
                    ScrollCaptureOverlay::instance().syncPauseHotkeyWithRuntimeState();
                    ScrollCaptureOverlay::instance().renderControlBar();
                }
            }, /*highPriority=*/true);
            m_spaceHotkeyRegistered = true;
        } else if (spec.finishAction == ScrollFinishAction::Cancelled) {
            kh.registerHookHotkey(spec.id, def, spec.name, []() {
                if (ScrollCapture::instance().isRunning()) {
                    ScrollCapture::instance().requestCancel();
                }
            }, /*highPriority=*/true);
        } else {
            const ScrollFinishAction action = spec.finishAction;
            kh.registerHookHotkey(spec.id, def, spec.name, [action]() {
                if (ScrollCapture::instance().isRunning()) {
                    ScrollCapture::instance().requestFinish(action);
                }
            }, /*highPriority=*/true);
        }
    }
    const auto& undo = bindings::get("long.undo");
    if (undo.isBound()) kh.registerHookHotkey(
        kHotkeyIdUndoLastSegment,
        {static_cast<core::ModKey>(undo.toWin32ModMask()),static_cast<UINT>(undo.vk)},
        "ScrollCapture.UndoLastSegment",
        []() {
            if (ScrollCapture::instance().isRunning() && ScrollCapture::instance().undoLastSegment()) {
                auto& ov = ScrollCaptureOverlay::instance();
                ov.syncPauseHotkeyWithRuntimeState();
                ov.syncFilmstripFromEngine();
                ov.renderControlBar(true);
                ov.renderDock(true);
            }
        },
        /*highPriority=*/true);
    m_hotkeysRegistered = true;
    syncPauseHotkeyWithRuntimeState();
}

void ScrollCaptureOverlay::unregisterTransientHotkeys() {
    if (!m_hotkeysRegistered) return;
    auto& kh = tools3000::core::KeyboardHook::instance();
    kh.unregisterHookHotkey(kHotkeyIdTogglePause);
    kh.unregisterHookHotkey(kHotkeyIdConfirm);
    kh.unregisterHookHotkey(kHotkeyIdPin);
    kh.unregisterHookHotkey(kHotkeyIdSaveAs);
    kh.unregisterHookHotkey(kHotkeyIdCopy);
    kh.unregisterHookHotkey(kHotkeyIdCancel);
    kh.unregisterHookHotkey(kHotkeyIdUndoLastSegment);
    m_spaceHotkeyRegistered = false;
    m_hotkeysRegistered = false;
}

void ScrollCaptureOverlay::releaseLayeredDib(LayeredDibCache& cache) noexcept {
    if (cache.memDc && cache.oldBmp) {
        SelectObject(cache.memDc, cache.oldBmp);
        cache.oldBmp = nullptr;
    }
    if (cache.dib) {
        DeleteObject(cache.dib);
        cache.dib = nullptr;
    }
    cache.bits = nullptr;
    if (cache.memDc) {
        DeleteDC(cache.memDc);
        cache.memDc = nullptr;
    }
    cache.width = 0;
    cache.height = 0;
}

bool ScrollCaptureOverlay::ensureLayeredDib(HDC screenDc, int width, int height, LayeredDibCache& cache) noexcept {
    if (!screenDc || width <= 0 || height <= 0 || width > 32768 || height > 32768) {
        return false;
    }
    const uint64_t totalBytes = static_cast<uint64_t>(width) * static_cast<uint64_t>(height) * 4ULL;
    if (totalBytes == 0 || totalBytes > (512ULL * 1024ULL * 1024ULL)) {
        return false;
    }

    if (cache.memDc && cache.dib && cache.bits && cache.width == width && cache.height == height) {
        std::memset(cache.bits, 0, static_cast<std::size_t>(totalBytes));
        return true;
    }

    releaseLayeredDib(cache);

    HDC memDc = CreateCompatibleDC(screenDc);
    if (!memDc) {
        return false;
    }

    BITMAPINFO bmi = {};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = width;
    bmi.bmiHeader.biHeight = -height;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    void* bits = nullptr;
    HBITMAP dib = CreateDIBSection(screenDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    if (!dib || !bits) {
        if (dib) DeleteObject(dib);
        DeleteDC(memDc);
        return false;
    }

    HGDIOBJ oldBmp = SelectObject(memDc, dib);
    if (!oldBmp || oldBmp == HGDI_ERROR) {
        DeleteObject(dib);
        DeleteDC(memDc);
        return false;
    }

    cache.memDc = memDc;
    cache.dib = dib;
    cache.oldBmp = oldBmp;
    cache.bits = bits;
    cache.width = width;
    cache.height = height;
    return true;
}

void ScrollCaptureOverlay::handleMainTargetDeviceLost() noexcept {
    m_d2dBitmap.Reset();
    m_brushFlash.Reset();
    m_brushBorder.Reset();
    m_brushBg.Reset();
    m_renderTarget.Reset();
    m_previewDirty = true;
    m_overlayBorderDirty = true;
}

void ScrollCaptureOverlay::handleControlTargetDeviceLost() noexcept {
    m_ctrlPanelBg.Reset();
    m_ctrlPanelBorder.Reset();
    m_ctrlPanelInnerHighlight.Reset();
    m_ctrlDividerBrush.Reset();
    m_ctrlTextPrimary.Reset();
    m_ctrlTextSecondary.Reset();
    m_ctrlTextOnPrimary.Reset();
    m_ctrlDotBrush.Reset();
    m_ctrlBtnHoverBg.Reset();
    m_ctrlBtnPressBg.Reset();
    m_ctrlKeycapBg.Reset();
    m_ctrlKeycapPrimaryBg.Reset();
    m_ctrlAccentBg.Reset();
    m_ctrlAccentHoverBg.Reset();
    m_ctrlDangerHoverBg.Reset();
    m_ctrlDangerIconBrush.Reset();
    tools3000::core::gpu::trimD2DRenderTargetResources(m_controlRenderTarget.Get());
    m_controlRenderTarget.Reset();
    m_controlBarDirty = true;
}

void ScrollCaptureOverlay::handleDockTargetDeviceLost() noexcept {
    m_dockBitmap.Reset();
    m_dockPanelBg.Reset();
    m_dockPanelBorder.Reset();
    m_dockViewportBg.Reset();
    m_dockCropMaskBrush.Reset();
    m_dockTextPrimary.Reset();
    m_dockTextSecondary.Reset();
    m_dockTextOnPrimary.Reset();
    m_dockAccentBrush.Reset();
    m_dockAccentHoverBrush.Reset();
    m_dockBtnBg.Reset();
    m_dockBtnHoverBg.Reset();
    m_dockBtnPressBg.Reset();
    m_dockHandleFill.Reset();
    m_dockHatchBrush.Reset();
    m_dockJumpPillBg.Reset();
    m_dockJumpPillHoverBg.Reset();
    m_dockBadgeBg.Reset();
    m_dockScrollTrackBrush.Reset();
    tools3000::core::gpu::trimD2DRenderTargetResources(m_dockRenderTarget.Get());
    m_dockRenderTarget.Reset();
    m_dockBitmapDirty = true;
    m_dockDirty = true;
}

void ScrollCaptureOverlay::handleLoupeTargetDeviceLost() noexcept {
    m_loupeSliceBitmap.Reset();
    tools3000::core::gpu::trimD2DRenderTargetResources(m_loupeRenderTarget.Get());
    m_loupeRenderTarget.Reset();
}

void ScrollCaptureOverlay::installTransientWheelHook() {
    if (!m_wheelHook) m_wheelHook = SetWindowsHookExW(WH_MOUSE_LL, scrollCaptureWheelHookProc, GetModuleHandleW(nullptr), 0);
    if (!m_navKeyHook) m_navKeyHook = SetWindowsHookExW(WH_KEYBOARD_LL, scrollCaptureNavKeyHookProc, GetModuleHandleW(nullptr), 0);
}
void ScrollCaptureOverlay::uninstallTransientWheelHook() noexcept {
    if (m_wheelHook) { UnhookWindowsHookEx(m_wheelHook); m_wheelHook = nullptr; }
    if (m_navKeyHook) { UnhookWindowsHookEx(m_navKeyHook); m_navKeyHook = nullptr; }
}

void ScrollCaptureOverlay::hide() {
    stopDockAutoScrollTimer();
    destroyCutLoupe();
    uninstallTransientWheelHook();
    if (m_overlayVisibleFlag) {
        m_overlayVisibleFlag = false;
        tools3000::core::KeyboardHook::instance().setScrollCaptureOverlayVisible(false);
    }
    unregisterTransientHotkeys();
    applyTransientOverlayShield(false);

    if (m_dockHwnd) {
        if (GetCapture() == m_dockHwnd) {
            ReleaseCapture();
        }
        DestroyWindow(m_dockHwnd);
        m_dockHwnd = nullptr;
    }
    if (m_controlHwnd) {
        if (GetCapture() == m_controlHwnd) {
            ReleaseCapture();
        }
        DestroyWindow(m_controlHwnd);
        m_controlHwnd = nullptr;
    }
    if (m_hwnd) {
        KillTimer(m_hwnd, 1);
        DestroyWindow(m_hwnd);
        m_hwnd = nullptr;
    }
    {
        std::lock_guard<std::mutex> lock(m_controlRectMutex);
        m_controlScreenRect = {};
        m_dockScreenRect = {};
    }
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_preview.release();
        m_previewDirty = false;
        m_d2dBitmap.Reset();
        m_dockFilmstripBgra.release();
        m_dockFullImgW = 0;
        m_dockFullImgH = 0;
        m_dockFilmstripRevision = 0;
        m_dockBitmapDirty = false;
        m_frameCount = 0;
    }
    m_dockVisible = false;
    m_dockCropTopRow = 0;
    m_dockCropBottomRow = 0;
    m_dockCropModified = false;
    m_dockScrollOffsetPx = 0.0f;
    m_dockAutoFollowBottom = true;
    m_dockDraggingHandle = 0;
    m_dockAutoScrollTimerActive = false;
    m_dockLastDragClientY = 0.0f;
    m_dockDraggingScroll = false;
    m_dockScrollDragStartY = 0.0f;
    m_dockScrollDragStartOffset = 0.0f;
    m_dockHovered = ScrollDockHitTarget::None;
    m_dockPressed = ScrollDockHitTarget::None;
    m_dockTrackingMouseLeave = false;
    m_dockDirty = true;
    m_hoveredBtn = ControlButtonId::None;
    m_pressedBtn = ControlButtonId::None;
    m_trackingMouseLeave = false;
    m_finishRequested = false;
    m_layoutCacheValid = false;
    m_controlBarDirty = true;
    resetOverlayBorderDirtyState();

    handleLoupeTargetDeviceLost();
    handleDockTargetDeviceLost();
    handleControlTargetDeviceLost();
    m_roundStrokeStyle.Reset();
    m_loupeDashStrokeStyle.Reset();

    handleMainTargetDeviceLost();
    m_statusFormat.Reset();
    m_metricsFormat.Reset();
    m_btnLabelFormat.Reset();
    m_keycapFormat.Reset();
    m_badgeFormat.Reset();
    m_dwriteFactory.Reset();
    m_d2dFactory.Reset();

    releaseLayeredDib(m_controlDibCache);
    releaseLayeredDib(m_overlayDibCache);
}

void ScrollCaptureOverlay::reloadTheme() {
    if (!m_hwnd && !m_controlHwnd && !m_dockHwnd) return;
    if (!createResources()) return;
    m_controlBarDirty = true;
    m_dockDirty = true;
    renderControlBar(true);
    renderDock(true);
    render();
}

bool ScrollCaptureOverlay::createResources() {
    if (!m_d2dFactory) {
        if (FAILED(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, m_d2dFactory.GetAddressOf()))) {
            return false;
        }
    }
    if (!m_dwriteFactory) {
        if (FAILED(DWriteCreateFactory(
                DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                reinterpret_cast<IUnknown**>(m_dwriteFactory.GetAddressOf())))) {
            return false;
        }
    }

    if (!m_roundStrokeStyle) {
        D2D1_STROKE_STYLE_PROPERTIES ssp = D2D1::StrokeStyleProperties(
            D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND,
            D2D1_LINE_JOIN_ROUND);
        m_d2dFactory->CreateStrokeStyle(ssp, nullptr, 0, &m_roundStrokeStyle);
    }
    if (!m_loupeDashStrokeStyle) {
        const float dashes[] = {5.0f, 3.5f};
        D2D1_STROKE_STYLE_PROPERTIES dashProps = D2D1::StrokeStyleProperties(
            D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND,
            D2D1_LINE_JOIN_ROUND, 4.0f, D2D1_DASH_STYLE_CUSTOM, 0.0f);
        m_d2dFactory->CreateStrokeStyle(dashProps, dashes, 2, &m_loupeDashStrokeStyle);
    }

    auto props = D2D1::RenderTargetProperties(
        D2D1_RENDER_TARGET_TYPE_DEFAULT,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
        96.0f, 96.0f, D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE, D2D1_FEATURE_LEVEL_DEFAULT);

    if (!m_renderTarget) {
        if (FAILED(m_d2dFactory->CreateDCRenderTarget(&props, &m_renderTarget))) return false;
    }

    const auto pal = FloatingGlassBar::resolveThemePalette();
    m_brushFlash.Reset();
    m_brushBorder.Reset();
    m_brushBg.Reset();
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), &m_brushFlash);
    m_renderTarget->CreateSolidColorBrush(pal.accent, &m_brushBorder);
    m_renderTarget->CreateSolidColorBrush(pal.panelBg, &m_brushBg);

    if (m_controlHwnd && !m_controlRenderTarget) {
        RECT ctrlRc{};
        GetClientRect(m_controlHwnd, &ctrlRc);
        const UINT32 cw = static_cast<UINT32>((std::max<LONG>)(1, ctrlRc.right - ctrlRc.left));
        const UINT32 ch = static_cast<UINT32>((std::max<LONG>)(1, ctrlRc.bottom - ctrlRc.top));
        D2D1_RENDER_TARGET_PROPERTIES hwndRtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE),
            96.0f, 96.0f);
        D2D1_HWND_RENDER_TARGET_PROPERTIES hwndProps = D2D1::HwndRenderTargetProperties(
            m_controlHwnd, D2D1::SizeU(cw, ch));
        if (FAILED(m_d2dFactory->CreateHwndRenderTarget(hwndRtProps, hwndProps, &m_controlRenderTarget))) {
            return false;
        }
        m_controlRenderTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
    }

    m_ctrlPanelBg.Reset();
    m_ctrlPanelBorder.Reset();
    m_ctrlPanelInnerHighlight.Reset();
    m_ctrlDividerBrush.Reset();
    m_ctrlTextPrimary.Reset();
    m_ctrlTextSecondary.Reset();
    m_ctrlTextOnPrimary.Reset();
    m_ctrlDotBrush.Reset();
    m_ctrlBtnHoverBg.Reset();
    m_ctrlBtnPressBg.Reset();
    m_ctrlKeycapBg.Reset();
    m_ctrlKeycapPrimaryBg.Reset();
    m_ctrlAccentBg.Reset();
    m_ctrlAccentHoverBg.Reset();
    m_ctrlDangerHoverBg.Reset();
    m_ctrlDangerIconBrush.Reset();

    if (m_controlRenderTarget) {
        const float accentLum = 0.2126f * pal.accent.r + 0.7152f * pal.accent.g + 0.0722f * pal.accent.b;
        const D2D1_COLOR_F onPrimary = accentLum > 0.68f
            ? D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 1.0f)
            : D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
        const D2D1_COLOR_F accentHover = D2D1::ColorF(
            std::clamp(pal.accent.r + (pal.isDark ? 0.06f : -0.05f), 0.0f, 1.0f),
            std::clamp(pal.accent.g + (pal.isDark ? 0.06f : -0.05f), 0.0f, 1.0f),
            std::clamp(pal.accent.b + (pal.isDark ? 0.06f : -0.05f), 0.0f, 1.0f),
            1.0f);

        const D2D1_COLOR_F opaquePanelBg = D2D1::ColorF(pal.panelBg.r, pal.panelBg.g, pal.panelBg.b, 1.0f);
        m_controlRenderTarget->CreateSolidColorBrush(opaquePanelBg, &m_ctrlPanelBg);
        m_controlRenderTarget->CreateSolidColorBrush(pal.panelOuterBorder, &m_ctrlPanelBorder);
        m_controlRenderTarget->CreateSolidColorBrush(pal.panelInnerHighlight, &m_ctrlPanelInnerHighlight);
        m_controlRenderTarget->CreateSolidColorBrush(pal.divider, &m_ctrlDividerBrush);
        m_controlRenderTarget->CreateSolidColorBrush(pal.textPrimary, &m_ctrlTextPrimary);
        m_controlRenderTarget->CreateSolidColorBrush(pal.textSecondary, &m_ctrlTextSecondary);
        m_controlRenderTarget->CreateSolidColorBrush(onPrimary, &m_ctrlTextOnPrimary);
        m_controlRenderTarget->CreateSolidColorBrush(pal.hoverBg, &m_ctrlBtnHoverBg);
        m_controlRenderTarget->CreateSolidColorBrush(pal.pressBg, &m_ctrlBtnPressBg);
        m_controlRenderTarget->CreateSolidColorBrush(
            pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.10f) : CaptureHudPalette::kChipAccentBg, &m_ctrlKeycapBg);
        m_controlRenderTarget->CreateSolidColorBrush(
            accentLum > 0.68f ? D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.14f)
                              : D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.18f),
            &m_ctrlKeycapPrimaryBg);
        m_controlRenderTarget->CreateSolidColorBrush(pal.accent, &m_ctrlAccentBg);
        m_controlRenderTarget->CreateSolidColorBrush(accentHover, &m_ctrlAccentHoverBg);
        m_controlRenderTarget->CreateSolidColorBrush(
            D2D1::ColorF(0.94f, 0.26f, 0.26f, pal.isDark ? 0.18f : 0.12f), &m_ctrlDangerHoverBg);
        m_controlRenderTarget->CreateSolidColorBrush(
            pal.isDark ? D2D1::ColorF(1.0f, 0.42f, 0.46f, 1.0f) : D2D1::ColorF(0.90f, 0.22f, 0.26f, 1.0f),
            &m_ctrlDangerIconBrush);
        m_controlRenderTarget->CreateSolidColorBrush(D2D1::ColorF(0.13f, 0.80f, 0.42f, 1.0f), &m_ctrlDotBrush);
    }

    if (m_dockHwnd && !m_dockRenderTarget) {
        RECT dockRc{};
        GetClientRect(m_dockHwnd, &dockRc);
        const UINT32 dw = static_cast<UINT32>((std::max<LONG>)(1, dockRc.right - dockRc.left));
        const UINT32 dh = static_cast<UINT32>((std::max<LONG>)(1, dockRc.bottom - dockRc.top));
        D2D1_RENDER_TARGET_PROPERTIES hwndRtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE),
            96.0f, 96.0f);
        D2D1_HWND_RENDER_TARGET_PROPERTIES hwndProps = D2D1::HwndRenderTargetProperties(
            m_dockHwnd, D2D1::SizeU(dw, dh));
        if (FAILED(m_d2dFactory->CreateHwndRenderTarget(hwndRtProps, hwndProps, &m_dockRenderTarget))) {
            return false;
        }
        m_dockRenderTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
    }

    m_dockPanelBg.Reset();
    m_dockPanelBorder.Reset();
    m_dockViewportBg.Reset();
    m_dockCropMaskBrush.Reset();
    m_dockTextPrimary.Reset();
    m_dockTextSecondary.Reset();
    m_dockTextOnPrimary.Reset();
    m_dockAccentBrush.Reset();
    m_dockAccentHoverBrush.Reset();
    m_dockBtnBg.Reset();
    m_dockBtnHoverBg.Reset();
    m_dockBtnPressBg.Reset();
    m_dockHandleFill.Reset();
    m_dockHatchBrush.Reset();
    m_dockJumpPillBg.Reset();
    m_dockJumpPillHoverBg.Reset();
    m_dockBadgeBg.Reset();
    m_dockScrollTrackBrush.Reset();

    if (m_dockRenderTarget) {
        const float accentLum = 0.2126f * pal.accent.r + 0.7152f * pal.accent.g + 0.0722f * pal.accent.b;
        const D2D1_COLOR_F onPrimary = accentLum > 0.68f
            ? D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 1.0f)
            : D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
        const D2D1_COLOR_F accentHover = D2D1::ColorF(
            std::clamp(pal.accent.r + (pal.isDark ? 0.06f : -0.05f), 0.0f, 1.0f),
            std::clamp(pal.accent.g + (pal.isDark ? 0.06f : -0.05f), 0.0f, 1.0f),
            std::clamp(pal.accent.b + (pal.isDark ? 0.06f : -0.05f), 0.0f, 1.0f),
            1.0f);
        const D2D1_COLOR_F opaqueBg = D2D1::ColorF(pal.panelBg.r, pal.panelBg.g, pal.panelBg.b, 1.0f);
        const D2D1_COLOR_F vpBg = pal.isDark
            ? D2D1::ColorF(0.06f, 0.07f, 0.09f, 1.0f)
            : D2D1::ColorF(0.92f, 0.94f, 0.97f, 1.0f);
        const D2D1_COLOR_F btnBg = pal.isDark
            ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.07f)
            : D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.05f);
        m_dockRenderTarget->CreateSolidColorBrush(opaqueBg, &m_dockPanelBg);
        m_dockRenderTarget->CreateSolidColorBrush(pal.panelBorder, &m_dockPanelBorder);
        m_dockRenderTarget->CreateSolidColorBrush(vpBg, &m_dockViewportBg);
        m_dockRenderTarget->CreateSolidColorBrush(D2D1::ColorF(0.04f, 0.06f, 0.10f, 0.62f), &m_dockCropMaskBrush);
        m_dockRenderTarget->CreateSolidColorBrush(pal.textPrimary, &m_dockTextPrimary);
        m_dockRenderTarget->CreateSolidColorBrush(pal.textSecondary, &m_dockTextSecondary);
        m_dockRenderTarget->CreateSolidColorBrush(onPrimary, &m_dockTextOnPrimary);
        m_dockRenderTarget->CreateSolidColorBrush(pal.accent, &m_dockAccentBrush);
        m_dockRenderTarget->CreateSolidColorBrush(accentHover, &m_dockAccentHoverBrush);
        m_dockRenderTarget->CreateSolidColorBrush(btnBg, &m_dockBtnBg);
        m_dockRenderTarget->CreateSolidColorBrush(pal.hoverBg, &m_dockBtnHoverBg);
        m_dockRenderTarget->CreateSolidColorBrush(pal.pressBg, &m_dockBtnPressBg);
        m_dockRenderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f), &m_dockHandleFill);
        m_dockRenderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f), &m_dockHatchBrush);
        m_dockRenderTarget->CreateSolidColorBrush(D2D1::ColorF(0.06f, 0.09f, 0.14f, 0.90f), &m_dockJumpPillBg);
        m_dockRenderTarget->CreateSolidColorBrush(D2D1::ColorF(0.11f, 0.16f, 0.25f, 0.96f), &m_dockJumpPillHoverBg);
        m_dockRenderTarget->CreateSolidColorBrush(D2D1::ColorF(0.05f, 0.08f, 0.13f, 0.92f), &m_dockBadgeBg);
        m_dockRenderTarget->CreateSolidColorBrush(
            pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.08f) : D2D1::ColorF(0.05f, 0.08f, 0.15f, 0.08f),
            &m_dockScrollTrackBrush);
        m_dockDirty = true;
    }

    m_statusFormat.Reset();
    m_metricsFormat.Reset();
    m_btnLabelFormat.Reset();
    m_keycapFormat.Reset();
    m_badgeFormat.Reset();
    m_layoutCacheValid = false;
    m_controlBarDirty = true;
    resetOverlayBorderDirtyState();

    const float statusFontPx  = (std::max)(12.0f, 12.6f * m_dpiScale);
    const float metricsFontPx = (std::max)(12.0f, 12.0f * m_dpiScale);
    const float btnFontPx     = (std::max)(12.0f, 12.4f * m_dpiScale);
    const float keycapFontPx  = (std::max)(12.0f, 12.0f * m_dpiScale);

    const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
    const wchar_t* monoFont = tools3000::core::resolveInstalledMonoFontFamily(m_dwriteFactory.Get());
    const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();

    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            statusFontPx, localeName, &m_statusFormat))) return false;

    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            metricsFontPx, localeName, &m_metricsFormat))) return false;

    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            btnFontPx, localeName, &m_btnLabelFormat))) return false;

    if (FAILED(m_dwriteFactory->CreateTextFormat(
            monoFont, nullptr, DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            keycapFontPx, L"en-US", &m_keycapFormat))) return false;

    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            metricsFontPx, localeName, &m_badgeFormat))) return false;

    m_badgeFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    m_badgeFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    m_badgeFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    tools3000::core::applyUiReadingDirection(m_badgeFormat.Get());

    m_statusFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    m_statusFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    m_statusFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    tools3000::core::applyUiReadingDirection(m_statusFormat.Get());
    m_metricsFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    m_metricsFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    m_metricsFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    tools3000::core::applyUiReadingDirection(m_metricsFormat.Get());

    Microsoft::WRL::ComPtr<IDWriteInlineObject> statusEllipsis;
    if (SUCCEEDED(m_dwriteFactory->CreateEllipsisTrimmingSign(m_statusFormat.Get(), &statusEllipsis))) {
        DWRITE_TRIMMING trimming{DWRITE_TRIMMING_GRANULARITY_CHARACTER, 0, 0};
        m_statusFormat->SetTrimming(&trimming, statusEllipsis.Get());
    }
    Microsoft::WRL::ComPtr<IDWriteInlineObject> metricsEllipsis;
    if (SUCCEEDED(m_dwriteFactory->CreateEllipsisTrimmingSign(m_metricsFormat.Get(), &metricsEllipsis))) {
        DWRITE_TRIMMING trimming{DWRITE_TRIMMING_GRANULARITY_CHARACTER, 0, 0};
        m_metricsFormat->SetTrimming(&trimming, metricsEllipsis.Get());
    }

    m_btnLabelFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(m_btnLabelFormat.Get());
    m_keycapFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    m_btnLabelFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    m_btnLabelFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    m_keycapFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    m_keycapFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

    return true;
}

float ScrollCaptureOverlay::measureTextWidth(const std::wstring& text, IDWriteTextFormat* fmt) const {
    if (text.empty() || !m_dwriteFactory || !fmt) return 0.0f;
    Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
    if (FAILED(m_dwriteFactory->CreateTextLayout(
            text.c_str(), static_cast<UINT32>(text.size()), fmt, 4096.0f, 256.0f, &layout)) || !layout) {
        return static_cast<float>(text.size()) * 13.0f * m_dpiScale;
    }
    DWRITE_TEXT_METRICS metrics{};
    if (FAILED(layout->GetMetrics(&metrics))) {
        return static_cast<float>(text.size()) * 13.0f * m_dpiScale;
    }
    return std::ceil(metrics.widthIncludingTrailingWhitespace);
}

ScrollControlBarLayoutSnapshot ScrollCaptureOverlay::rebuildLayout(
    int workWidth, const std::wstring& statusText, const std::wstring& metricsStr, bool isPausedOrHold) {
    if (m_layoutCacheValid &&
        m_cachedLayoutWorkWidth == workWidth &&
        std::abs(m_cachedLayoutScale - m_dpiScale) <= 0.001f &&
        m_cachedLayoutChinese == m_isChinese &&
        m_cachedLayoutPausedOrHold == isPausedOrHold &&
        m_cachedLayoutStatus == statusText &&
        m_cachedLayoutMetrics == metricsStr) {
        return m_cachedLayoutSnap;
    }

    const auto snap = buildControlBarLayout(
        m_dpiScale, m_isChinese, isPausedOrHold, workWidth,
        m_dwriteFactory.Get(), m_statusFormat.Get(), m_metricsFormat.Get(),
        m_btnLabelFormat.Get(), m_keycapFormat.Get(),
        statusText, metricsStr);

    static constexpr std::array<ControlButtonId, 6> kButtonIds = {
        ControlButtonId::TogglePause,
        ControlButtonId::Pin,
        ControlButtonId::SaveAs,
        ControlButtonId::Cancel,
        ControlButtonId::Confirm,
        ControlButtonId::Shortcuts
    };
    for (std::size_t i = 0; i < kButtonIds.size(); ++i) {
        m_buttonRects[i] = {kButtonIds[i], snap.buttonRects[i]};
    }
    m_cachedLayoutSnap = snap;
    m_cachedLayoutWorkWidth = workWidth;
    m_cachedLayoutScale = m_dpiScale;
    m_cachedLayoutChinese = m_isChinese;
    m_cachedLayoutPausedOrHold = isPausedOrHold;
    m_cachedLayoutStatus = statusText;
    m_cachedLayoutMetrics = metricsStr;
    m_layoutCacheValid = true;
    return snap;
}

ScrollControlBarLayoutSnapshot ScrollCaptureOverlay::computeControlBarLayoutForTest(
    float dpiScale, bool isChinese, bool isPaused, int workWidth) {
    const float prevScale = m_dpiScale;
    const bool prevZh = m_isChinese;
    m_dpiScale = (dpiScale > 0.0f) ? dpiScale : 1.0f;
    m_isChinese = isChinese;
    createResources();

    const auto snap = buildControlBarLayout(
        m_dpiScale, m_isChinese, isPaused, workWidth,
        m_dwriteFactory.Get(), m_statusFormat.Get(), m_metricsFormat.Get(),
        m_btnLabelFormat.Get(), m_keycapFormat.Get());

    m_dpiScale = prevScale;
    m_isChinese = prevZh;
    if (m_hwnd || m_controlHwnd) {
        createResources();
    }
    return snap;
}

void ScrollCaptureOverlay::show(RECT captureRect) {
    m_captureRect = captureRect;
    m_dpiScale = scrollOverlayDpiScale(captureRect);
    m_isChinese = tools3000::core::isUiLanguageChinese();

    // 若上一次会话窗口仍在，先彻底重置以重新绑定当前显示器 DPI 资源
    if (m_hwnd || m_controlHwnd || m_dockHwnd) {
        hide();
    }
    if (!initialize()) return;
    if (m_controlHwnd) {
        m_controlCaptureExcluded = tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_controlHwnd, true);
    }
    if (m_dockHwnd) {
        m_dockCaptureExcluded = tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_dockHwnd, true);
    }

    applyTransientOverlayShield(true);
    registerTransientHotkeys();
    installTransientWheelHook();

    m_lastThumbScreenRect = {};
    m_hasThumbRect = false;
    m_desiredBarWidth = 0;
    m_desiredBarHeight = 0;
    m_finishRequested = false;
    m_hoveredBtn = ControlButtonId::None;
    m_pressedBtn = ControlButtonId::None;
    m_layoutCacheValid = false;
    m_controlBarDirty = true;
    resetOverlayBorderDirtyState();
    m_dockVisible = false;
    m_dockCropTopRow = 0;
    m_dockCropBottomRow = 0;
    m_dockCropModified = false;
    m_dockScrollOffsetPx = 0.0f;
    m_dockAutoFollowBottom = true;
    m_dockDraggingHandle = 0;
    m_dockAutoScrollTimerActive = false;
    m_dockLastDragClientY = 0.0f;
    m_dockDraggingScroll = false;
    m_dockScrollDragStartY = 0.0f;
    m_dockScrollDragStartOffset = 0.0f;
    m_dockHovered = ScrollDockHitTarget::None;
    m_dockPressed = ScrollDockHitTarget::None;
    m_dockDirty = true;

    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_preview.release();
        m_previewDirty = false;
        m_d2dBitmap.Reset();
        m_dockFilmstripBgra.release();
        m_dockBitmap.Reset();
        m_dockFullImgW = 0;
        m_dockFullImgH = 0;
        m_dockFilmstripRevision = 0;
        m_dockBitmapDirty = false;
        m_frameCount = 0;
        m_lastFlashTime = GetTickCount64();
    }

    // 首次展示前即用真实工作区宽度与 DWrite 测量预计算控制栏尺寸，消除首帧宽跳变闪烁
    {
        const POINT capCenter{(m_captureRect.left + m_captureRect.right) / 2,
                              (m_captureRect.top + m_captureRect.bottom) / 2};
        const HMONITOR mon = MonitorFromPoint(capCenter, MONITOR_DEFAULTTONEAREST);
        const RECT work = tools3000::core::dpi::workArea(mon);
        const int workWidth = static_cast<int>(work.right - work.left);
        const std::wstring initStatus = m_isChinese ? L"正在自动滚动采集" : L"Auto scrolling";
        const std::wstring initMetrics = m_isChinese ? L"准备采集中..." : L"Preparing...";
        const auto initSnap = rebuildLayout(workWidth, initStatus, initMetrics, false);
        m_desiredBarWidth = initSnap.barWidth;
        m_desiredBarHeight = initSnap.barHeight;
    }

    updateControlPlacement(nullptr);

    ShowWindow(m_hwnd, SW_SHOWNA);
    ShowWindow(m_controlHwnd, SW_SHOWNA);
    // 确保可交互控制栏 Z 序绝对压在全屏指示框之上
    SetWindowPos(m_controlHwnd, HWND_TOPMOST, 0, 0, 0, 0,
                 SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    m_overlayVisibleFlag = true;
    tools3000::core::KeyboardHook::instance().setScrollCaptureOverlayVisible(true);

    SetTimer(m_hwnd, 1, 33, nullptr);
    render();
    renderControlBar(true);
}

bool ScrollCaptureOverlay::isPointInDockWindow(POINT screenPt) const noexcept {
    RECT dock{};
    {
        std::lock_guard<std::mutex> lock(m_controlRectMutex);
        dock = m_dockScreenRect;
    }
    if (dock.right <= dock.left || dock.bottom <= dock.top) return false;
    return screenPt.x >= dock.left && screenPt.x <= dock.right &&
           screenPt.y >= dock.top && screenPt.y <= dock.bottom;
}

bool ScrollCaptureOverlay::isPointInControlZone(POINT screenPt) const {
    RECT ctrl{};
    RECT dock{};
    {
        std::lock_guard<std::mutex> lock(m_controlRectMutex);
        ctrl = m_controlScreenRect;
        dock = m_dockScreenRect;
    }
    const int ctrlPad = static_cast<int>(std::lround(28.0f * m_dpiScale));
    if (ctrl.right > ctrl.left && ctrl.bottom > ctrl.top &&
        screenPt.x >= ctrl.left - ctrlPad && screenPt.x <= ctrl.right + ctrlPad &&
        screenPt.y >= ctrl.top - ctrlPad && screenPt.y <= ctrl.bottom + ctrlPad) {
        return true;
    }
    const int dockPad = static_cast<int>(std::lround(16.0f * m_dpiScale));
    if (dock.right > dock.left && dock.bottom > dock.top &&
        screenPt.x >= dock.left - dockPad && screenPt.x <= dock.right + dockPad &&
        screenPt.y >= dock.top - dockPad && screenPt.y <= dock.bottom + dockPad) {
        return true;
    }
    return false;
}

void ScrollCaptureOverlay::updateControlPlacement(const RECT* thumbScreenRect) {
    if (!m_controlHwnd) return;
    // 按下按钮期间冻结控制栏位置与尺寸，绝不在用户按下到松手的间隙移动按钮导致吞点击
    if (m_pressedBtn != ControlButtonId::None) return;

    const POINT center{(m_captureRect.left + m_captureRect.right) / 2,
                       (m_captureRect.top + m_captureRect.bottom) / 2};
    const HMONITOR mon = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
    const RECT work = tools3000::core::dpi::workArea(mon);

    MONITORINFO mi{sizeof(MONITORINFO)};
    RECT monRect = work;
    if (mon && GetMonitorInfoW(mon, &mi)) {
        monRect = mi.rcMonitor;
    }

    const RECT virtRect{
        GetSystemMetrics(SM_XVIRTUALSCREEN),
        GetSystemMetrics(SM_YVIRTUALSCREEN),
        GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN),
        GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN)
    };

    const int barW = m_desiredBarWidth > 0
        ? m_desiredBarWidth
        : static_cast<int>(std::lround(720.0f * m_dpiScale));
    const int barH = m_desiredBarHeight > 0
        ? m_desiredBarHeight
        : static_cast<int>(std::lround(46.0f * m_dpiScale));
    const int gap  = static_cast<int>(std::lround(12.0f * m_dpiScale));
    const int edge = static_cast<int>(std::lround(10.0f * m_dpiScale));
    const int tightEdge = static_cast<int>(std::lround(4.0f * m_dpiScale));

    auto clampToBounds = [&](const RECT& bounds, int inset, int x, int y) -> RECT {
        const int cx = std::clamp(x, static_cast<int>(bounds.left) + inset,
                                  std::max(static_cast<int>(bounds.left) + inset, static_cast<int>(bounds.right) - barW - inset));
        const int cy = std::clamp(y, static_cast<int>(bounds.top) + inset,
                                  std::max(static_cast<int>(bounds.top) + inset, static_cast<int>(bounds.bottom) - barH - inset));
        return RECT{cx, cy, cx + barW, cy + barH};
    };

    const std::array<RECT, 10> candidates = {
        // 1~5. 当前屏幕工作区外侧停靠（最符合截图工具栏肌肉记忆）
        clampToBounds(work, edge, m_captureRect.right - barW, m_captureRect.bottom + gap),
        clampToBounds(work, edge, m_captureRect.right - barW, m_captureRect.top - barH - gap),
        clampToBounds(work, edge, m_captureRect.left, m_captureRect.bottom + gap),
        clampToBounds(work, edge, m_captureRect.right + gap, m_captureRect.bottom - barH),
        clampToBounds(work, edge, m_captureRect.left - barW - gap, m_captureRect.bottom - barH),
        // 6~7. 最大化窗口选区场景：允许停靠在物理显示器边缘（如任务栏上方/内部），严防侵入选区像素
        clampToBounds(monRect, tightEdge, m_captureRect.right - barW, m_captureRect.bottom + tightEdge),
        clampToBounds(monRect, tightEdge, m_captureRect.right - barW, m_captureRect.top - barH - tightEdge),
        // 8~9. 多屏全屏框选场景：允许停靠在相邻副屏紧贴选区外侧
        clampToBounds(virtRect, edge, m_captureRect.right + gap, m_captureRect.bottom - barH),
        clampToBounds(virtRect, edge, m_captureRect.left - barW - gap, m_captureRect.bottom - barH),
        // 10. 单屏 100% 物理全屏极端兜底：停靠于工作区右下角
        clampToBounds(work, edge, work.right - barW - edge, work.bottom - barH - edge)
    };

    RECT chosen = candidates.back();
    const int pad = static_cast<int>(std::lround(3.0f * m_dpiScale));
    for (std::size_t i = 0; i < candidates.size(); ++i) {
        const RECT& c = candidates[i];
        const bool hitsCapture = rectsOverlap(c, m_captureRect, pad);
        const bool hitsThumb = (thumbScreenRect != nullptr) && rectsOverlap(c, *thumbScreenRect, pad);
        if (!hitsCapture && !hitsThumb) {
            chosen = c;
            break;
        }
    }

    RECT current{};
    {
        std::lock_guard<std::mutex> lock(m_controlRectMutex);
        current = m_controlScreenRect;
        m_controlScreenRect = chosen;
    }

    if (current.left != chosen.left || current.top != chosen.top ||
        current.right != chosen.right || current.bottom != chosen.bottom) {
        const int w = chosen.right - chosen.left;
        const int h = chosen.bottom - chosen.top;
        SetWindowPos(m_controlHwnd, HWND_TOPMOST,
                     chosen.left, chosen.top, w, h,
                     SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        tools3000::core::WinUtils::applyUniversalRoundedCorners(
            m_controlHwnd, w, h, static_cast<int>(std::lround(14.0f * m_dpiScale)));
        if (m_controlRenderTarget) {
            m_controlRenderTarget->Resize(D2D1::SizeU(
                static_cast<UINT32>((std::max)(1, w)),
                static_cast<UINT32>((std::max)(1, h))));
        }
        m_controlBarDirty = true;
    }
}

void ScrollCaptureOverlay::updatePreview(const cv::Mat& stitched, int frameCount) {
    if (!m_hwnd) return;
    cv::Mat previewBgra;
    if (!stitched.empty()) {
        const int targetWidth = std::max(1, static_cast<int>(std::lround(210.0f * m_dpiScale)));
        const int maxHeight = std::max(
            static_cast<int>(std::lround(140.0f * m_dpiScale)), std::min(
            static_cast<int>(std::lround(500.0f * m_dpiScale)),
            GetSystemMetrics(SM_CYVIRTUALSCREEN) -
                static_cast<int>(std::lround(100.0f * m_dpiScale))));
        const int sourceRows = std::max(1, maxHeight * stitched.cols / targetWidth);
        const int rows = std::min(stitched.rows, sourceRows);
        const cv::Mat recent = stitched(cv::Rect(0, stitched.rows - rows, stitched.cols, rows));
        const double scale = std::min(
            static_cast<double>(targetWidth) / recent.cols,
            static_cast<double>(maxHeight) / recent.rows);
        cv::Mat resized;
        cv::resize(recent, resized, cv::Size(
            std::max(1, static_cast<int>(recent.cols * scale)),
            std::max(1, static_cast<int>(recent.rows * scale))), 0, 0, cv::INTER_AREA);
        cv::cvtColor(resized, previewBgra, cv::COLOR_BGR2BGRA);
    }

    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_preview = std::move(previewBgra);
        m_frameCount = frameCount;
        m_lastFlashTime = GetTickCount64();
        m_previewDirty = true;
    }
}

void ScrollCaptureOverlay::render() {
    if (!m_hwnd) return;
    if (!m_renderTarget && !createResources()) return;

    syncPauseHotkeyWithRuntimeState();

    RECT rc{};
    GetClientRect(m_hwnd, &rc);
    const int width = rc.right - rc.left;
    const int height = rc.bottom - rc.top;
    if (width <= 0 || height <= 0) return;

    const auto runtimeState = ScrollCapture::instance().runtimeState();
    const uint64_t nowOverlayTick = GetTickCount64();
    const uint64_t tooFastOverlayTick = ScrollCapture::instance().lastScrollTooFastTickMs();
    const bool overlayScrollTooFast =
        ScrollCapture::instance().isOverlapLost() ||
        (tooFastOverlayTick > 0 && nowOverlayTick >= tooFastOverlayTick && (nowOverlayTick - tooFastOverlayTick) < 1800);
    const int borderColorId =
        (overlayScrollTooFast || runtimeState == ScrollRuntimeState::HoldAtBottom)
            ? 2
            : ((runtimeState == ScrollRuntimeState::PausedManual) ? 1 : 0);

    const uint64_t elapsed = (nowOverlayTick >= m_lastFlashTime) ? (nowOverlayTick - m_lastFlashTime) : 260ULL;
    float flashOpacity = 0.0f;
    if (elapsed < 260) {
        flashOpacity = 1.0f - (static_cast<float>(elapsed) / 260.0f);
    }
    const bool hasFlashNow = (flashOpacity > 0.01f);

    // 脏检查守卫：停稳态（边框色/选区/尺寸未变且 260ms 脉冲已落定清零）0 绘图、0 全屏 UpdateLayeredWindow 上传，
    // 彻底消除 4K 全屏每秒 30 次 30MB 位图同步合成拖卡底层窗口与鼠标移动。
    const bool needRepaintBorder = shouldRepaintMainBorderOverlay(
        m_overlayBorderDirty,
        m_renderTarget != nullptr,
        borderColorId,
        m_lastOverlayBorderColorId,
        width,
        height,
        m_lastOverlayClientW,
        m_lastOverlayClientH,
        m_captureRect,
        m_lastOverlayCaptureRect,
        hasFlashNow,
        m_lastOverlayHadFlash);

    if (needRepaintBorder) {
        HDC hdcScreen = GetDC(nullptr);
        if (!hdcScreen) return;
        if (!ensureLayeredDib(hdcScreen, width, height, m_overlayDibCache)) {
            ReleaseDC(nullptr, hdcScreen);
            return;
        }

        RECT bindRect = {0, 0, width, height};
        if (FAILED(m_renderTarget->BindDC(m_overlayDibCache.memDc, &bindRect))) {
            handleMainTargetDeviceLost();
            ReleaseDC(nullptr, hdcScreen);
            return;
        }

        m_renderTarget->BeginDraw();
        m_renderTarget->Clear(D2D1::ColorF(0, 0, 0, 0));

        if (borderColorId == 2) {
            m_brushBorder->SetColor(D2D1::ColorF(0.96f, 0.62f, 0.04f, 1.0f)); // 琥珀金预警 / 触底驻留
        } else if (borderColorId == 1) {
            m_brushBorder->SetColor(D2D1::ColorF(0.22f, 0.74f, 0.97f, 1.0f)); // 手动接管天青蓝
        } else {
            m_brushBorder->SetColor(D2D1::ColorF(0.13f, 0.77f, 0.37f, 1.0f)); // 自动滚动翡翠绿
        }

        const int screenX = GetSystemMetrics(SM_XVIRTUALSCREEN);
        const int screenY = GetSystemMetrics(SM_YVIRTUALSCREEN);

        const D2D1_RECT_F cRect = D2D1::RectF(
            static_cast<float>(m_captureRect.left - screenX),
            static_cast<float>(m_captureRect.top - screenY),
            static_cast<float>(m_captureRect.right - screenX),
            static_cast<float>(m_captureRect.bottom - screenY));

        // 外扩绘制指示边框，绝不侵入 m_captureRect 内部像素
        const float borderStroke = 2.5f * m_dpiScale;
        const float borderOutset = borderStroke * 0.5f + 2.0f * m_dpiScale;
        const D2D1_RECT_F borderRect = D2D1::RectF(
            cRect.left - borderOutset,
            cRect.top - borderOutset,
            cRect.right + borderOutset,
            cRect.bottom + borderOutset);
        m_renderTarget->DrawRectangle(&borderRect, m_brushBorder.Get(), borderStroke);

        if (hasFlashNow) {
            const float flashStroke = 4.5f * m_dpiScale;
            const float flashOutset = borderOutset + borderStroke * 0.5f + flashStroke * 0.5f;
            const D2D1_RECT_F flashRect = D2D1::RectF(
                cRect.left - flashOutset,
                cRect.top - flashOutset,
                cRect.right + flashOutset,
                cRect.bottom + flashOutset);
            m_brushFlash->SetOpacity(flashOpacity * 0.55f);
            m_renderTarget->DrawRectangle(&flashRect, m_brushFlash.Get(), flashStroke);
        }

        // 实时预览缩略图已全面升维至独立硬件隐形可交互侧边胶片舱 (Tools3000_ScrollCaptureDock)，
        // m_hwnd 专注极致轻量的外扩状态框与捕获脉冲，0 冗余像素拷贝。
        const HRESULT endHr = m_renderTarget->EndDraw();
        if (endHr == D2DERR_RECREATE_TARGET || endHr == DXGI_ERROR_DEVICE_REMOVED || endHr == DXGI_ERROR_DEVICE_RESET) {
            handleMainTargetDeviceLost();
            ReleaseDC(nullptr, hdcScreen);
            return;
        }

        if (SUCCEEDED(endHr)) {
            POINT ptSrc = {0, 0};
            SIZE size = {width, height};
            BLENDFUNCTION blend = {AC_SRC_OVER, 0, 255, AC_SRC_ALPHA};
            UpdateLayeredWindow(m_hwnd, hdcScreen, nullptr, &size, m_overlayDibCache.memDc, &ptSrc, 0, &blend, ULW_ALPHA);
            m_overlayBorderDirty = false;
            m_lastOverlayBorderColorId = borderColorId;
            m_lastOverlayCaptureRect = m_captureRect;
            m_lastOverlayClientW = width;
            m_lastOverlayClientH = height;
            m_lastOverlayHadFlash = hasFlashNow;
        }

        ReleaseDC(nullptr, hdcScreen);
    }

    m_lastThumbScreenRect = {};
    m_hasThumbRect = false;
    updateControlPlacement(nullptr);
    renderControlBar(false);
    syncFilmstripFromEngine();
    updateDockPlacement();
    renderDock(false);
}

void ScrollCaptureOverlay::syncFilmstripFromEngine() {
    ScrollFilmstripSnapshot snap{};
    if (!ScrollCapture::instance().copyFilmstripSnapshot(snap, m_dockFilmstripRevision)) {
        // 兼容直接调用 updatePreview(...) 的离线单测路径
        std::lock_guard<std::mutex> lock(m_mutex);
        if (m_dockFilmstripBgra.empty() && !m_preview.empty()) {
            m_dockFilmstripBgra = m_preview.clone();
            const SIZE dims = ScrollCapture::instance().stitchedDimensions();
            m_dockFullImgW = dims.cx > 0 ? dims.cx : m_preview.cols;
            m_dockFullImgH = dims.cy > 0 ? dims.cy : m_preview.rows;
            m_dockCropBottomRow = m_dockFullImgH;
            m_dockBitmapDirty = true;
            m_dockDirty = true;
        }
        return;
    }

    const int prevFullH = m_dockFullImgH;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_dockFilmstripBgra = std::move(snap.bgra);
        m_dockFullImgW = snap.fullWidth;
        m_dockFullImgH = snap.fullHeight;
        m_dockFilmstripRevision = snap.revision;
        m_dockBitmapDirty = true;
    }

    if (!m_dockCropModified) {
        m_dockCropTopRow = 0;
        m_dockCropBottomRow = m_dockFullImgH;
    } else {
        // 若用户已裁切过顶部但底部未动（停在旧底边），随新帧生长同步扩展底边
        if (m_dockCropBottomRow >= prevFullH && prevFullH > 0) {
            m_dockCropBottomRow = m_dockFullImgH;
        }
        const auto clamped = ScrollCaptureEditorOverlay::clampScrollCropRange(
            {m_dockCropTopRow, m_dockCropBottomRow, 0, (std::max)(1, m_dockFullImgW)},
            (std::max)(1, m_dockFullImgW), (std::max)(1, m_dockFullImgH));
        m_dockCropTopRow = clamped.topRow;
        m_dockCropBottomRow = clamped.bottomRow;
        ScrollCapture::instance().setPendingCropRows(m_dockCropTopRow, m_dockCropBottomRow);
    }
    m_dockDirty = true;
}

void ScrollCaptureOverlay::updateDockPlacement() {
    if (!m_dockHwnd) return;
    if (m_dockDraggingHandle != 0 || m_dockDraggingScroll || m_dockPressed != ScrollDockHitTarget::None) return;

    bool hasFilmstrip = false;
    int fullW = 0;
    int fullH = 0;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        hasFilmstrip = !m_dockFilmstripBgra.empty() && m_dockFullImgW > 0 && m_dockFullImgH > 0;
        fullW = m_dockFullImgW;
        fullH = m_dockFullImgH;
    }
    if (!hasFilmstrip) {
        if (m_dockVisible) {
            ShowWindow(m_dockHwnd, SW_HIDE);
            m_dockVisible = false;
            std::lock_guard<std::mutex> lock(m_controlRectMutex);
            m_dockScreenRect = {};
        }
        return;
    }

    const POINT capCenter{(m_captureRect.left + m_captureRect.right) / 2,
                          (m_captureRect.top + m_captureRect.bottom) / 2};
    const HMONITOR mon = MonitorFromPoint(capCenter, MONITOR_DEFAULTTONEAREST);
    const RECT work = tools3000::core::dpi::workArea(mon);
    RECT ctrlRect{};
    {
        std::lock_guard<std::mutex> lock(m_controlRectMutex);
        ctrlRect = m_controlScreenRect;
    }

    const SIZE targetSz = computeScrollDockTargetSize(fullW, fullH, work, m_dpiScale);
    const auto placement = computeScrollDockPlacement(
        m_captureRect, work, ctrlRect, targetSz.cx, targetSz.cy, m_dpiScale);
    const RECT chosen = placement.dockRect;

    RECT current{};
    {
        std::lock_guard<std::mutex> lock(m_controlRectMutex);
        current = m_dockScreenRect;
        m_dockScreenRect = chosen;
    }

    const bool movedOrResized =
        current.left != chosen.left || current.top != chosen.top ||
        current.right != chosen.right || current.bottom != chosen.bottom;

    if (movedOrResized || !m_dockVisible) {
        const int w = (std::max)(1, static_cast<int>(chosen.right - chosen.left));
        const int h = (std::max)(1, static_cast<int>(chosen.bottom - chosen.top));
        SetWindowPos(m_dockHwnd, HWND_TOPMOST, chosen.left, chosen.top, w, h,
                     SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        tools3000::core::WinUtils::applyUniversalRoundedCorners(
            m_dockHwnd, w, h, static_cast<int>(std::lround(12.0f * m_dpiScale)));
        if (m_dockRenderTarget) {
            m_dockRenderTarget->Resize(D2D1::SizeU(static_cast<UINT32>(w), static_cast<UINT32>(h)));
        }
        if (!m_dockVisible) {
            ShowWindow(m_dockHwnd, SW_SHOWNA);
            SetWindowPos(m_dockHwnd, HWND_TOPMOST, 0, 0, 0, 0,
                         SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            m_dockVisible = true;
        }
        m_dockDirty = true;
    }
}

void ScrollCaptureOverlay::renderDock(bool forceRedraw) {
    if (!m_dockHwnd || !m_dockVisible) return;
    if (!forceRedraw && !m_dockDirty) return;
    if (!m_dockRenderTarget && !createResources()) return;
    if (!m_dockRenderTarget) return;

    RECT rc{};
    GetClientRect(m_dockHwnd, &rc);
    const float w = static_cast<float>((std::max<LONG>)(1, rc.right - rc.left));
    const float h = static_cast<float>((std::max<LONG>)(1, rc.bottom - rc.top));
    const float s = m_dpiScale;

    cv::Mat filmstripCopy;
    int fullW = 0;
    int fullH = 0;
    bool needUpload = false;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        fullW = m_dockFullImgW;
        fullH = m_dockFullImgH;
        if (m_dockBitmapDirty && !m_dockFilmstripBgra.empty()) {
            filmstripCopy = m_dockFilmstripBgra.clone();
            m_dockBitmapDirty = false;
            needUpload = true;
        }
    }
    if (needUpload && !filmstripCopy.empty()) {
        m_dockBitmap.Reset();
        D2D1_BITMAP_PROPERTIES props = D2D1::BitmapProperties(
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
        m_dockRenderTarget->CreateBitmap(
            D2D1::SizeU(static_cast<UINT32>(filmstripCopy.cols), static_cast<UINT32>(filmstripCopy.rows)),
            filmstripCopy.data,
            static_cast<UINT32>(filmstripCopy.step),
            &props,
            &m_dockBitmap);
    }

    const int effBottom = (m_dockCropBottomRow > 0 && m_dockCropBottomRow <= fullH) ? m_dockCropBottomRow : fullH;
    const bool canUndo = ScrollCapture::instance().canUndoLastSegment();
    const auto preliminaryLayout = computeScrollDockLayout(
        w, h, fullW, fullH, m_dockCropTopRow, effBottom, m_dockScrollOffsetPx, m_dockCropModified, s, canUndo);
    if (m_dockAutoFollowBottom && m_dockDraggingHandle == 0 && !m_dockDraggingScroll) {
        m_dockScrollOffsetPx = preliminaryLayout.maxScrollPx;
    } else {
        m_dockScrollOffsetPx = preliminaryLayout.clampedScrollPx;
    }
    const auto layout = computeScrollDockLayout(
        w, h, fullW, fullH, m_dockCropTopRow, effBottom, m_dockScrollOffsetPx, m_dockCropModified, s, canUndo);
    m_lastDockLayout = layout;

    const auto state = ScrollCapture::instance().runtimeState();
    const bool isAutoScrolling = (state == ScrollRuntimeState::AutoScrolling);

    m_dockRenderTarget->BeginDraw();
    // 1. 与主工具栏同源的双主题微晶垂直渐变 + 顶部 1px 玻璃高光内环 + 细腻内描边
    const auto dockPal = FloatingGlassBar::resolveThemePalette();
    FloatingGlassBar::drawOpaqueGlassSurface(
        m_dockRenderTarget.Get(), D2D1::RectF(0.0f, 0.0f, w, h), 12.0f * s, dockPal.isDark);

    // 2. 顶部精简信息条（裁切后实时像素维度 + 重置 + 撤回上帧 + 速度三档切换）
    const int keptH = (std::max)(0, effBottom - m_dockCropTopRow);
    const std::wstring headerTitle = m_dockCropModified
        ? (std::to_wstring(fullW) + L" \u00D7 " + std::to_wstring(keptH))
        : (tools3000::core::trWCstrFor(m_isChinese, L"长图预览", L"Long Preview") +
           std::wstring(L" \u00B7 ") + std::to_wstring(fullH) + L"px");
    const float leftmostBtnX = layout.showResetBtn
        ? layout.resetBtnRect.left
        : (layout.showUndoBtn ? layout.undoBtnRect.left : layout.speedBtnRect.left);
    const float titleRight = leftmostBtnX - 6.0f * s;
    const D2D1_RECT_F titleRect = D2D1::RectF(
        layout.headerRect.left + 2.0f * s, layout.headerRect.top,
        (std::max)(layout.headerRect.left + 20.0f * s, titleRight), layout.headerRect.bottom);
    if (m_statusFormat) {
        m_dockRenderTarget->DrawTextW(
            headerTitle.c_str(), static_cast<UINT32>(headerTitle.size()),
            m_statusFormat.Get(), titleRect, m_dockTextPrimary.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    if (layout.showResetBtn) {
        const bool hov = (m_dockHovered == ScrollDockHitTarget::ResetCrop);
        const bool prs = (m_dockPressed == ScrollDockHitTarget::ResetCrop);
        const D2D1_ROUNDED_RECT resetRR = D2D1::RoundedRect(layout.resetBtnRect, 6.0f * s, 6.0f * s);
        m_dockRenderTarget->FillRoundedRectangle(
            resetRR, prs ? m_dockBtnPressBg.Get() : (hov ? m_dockBtnHoverBg.Get() : m_dockBtnBg.Get()));
        const std::wstring resetLabel = tools3000::core::trWCstrFor(m_isChinese, L"重置", L"Reset");
        if (m_badgeFormat) {
            m_dockRenderTarget->DrawTextW(
                resetLabel.c_str(), static_cast<UINT32>(resetLabel.size()),
                m_badgeFormat.Get(), layout.resetBtnRect, m_dockAccentBrush.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    if (layout.showUndoBtn) {
        const bool hov = (m_dockHovered == ScrollDockHitTarget::UndoSegment);
        const bool prs = (m_dockPressed == ScrollDockHitTarget::UndoSegment);
        const D2D1_ROUNDED_RECT undoRR = D2D1::RoundedRect(layout.undoBtnRect, 6.0f * s, 6.0f * s);
        m_dockRenderTarget->FillRoundedRectangle(
            undoRR, prs ? m_dockBtnPressBg.Get() : (hov ? m_dockBtnHoverBg.Get() : m_dockBtnBg.Get()));
        drawMiniUndoIcon(
            m_dockRenderTarget.Get(), m_roundStrokeStyle.Get(), layout.undoBtnRect,
            hov ? m_dockAccentBrush.Get() : m_dockTextPrimary.Get(), s);
    }

    {
        const bool hov = (m_dockHovered == ScrollDockHitTarget::CycleSpeed);
        const bool prs = (m_dockPressed == ScrollDockHitTarget::CycleSpeed);
        const auto speedPreset = ScrollCapture::instance().scrollSpeedPreset();
        const D2D1_ROUNDED_RECT speedRR = D2D1::RoundedRect(layout.speedBtnRect, 6.0f * s, 6.0f * s);
        m_dockRenderTarget->FillRoundedRectangle(
            speedRR, prs ? m_dockBtnPressBg.Get() : (hov ? m_dockBtnHoverBg.Get() : m_dockBtnBg.Get()));
        const std::wstring speedLabel = (speedPreset == ScrollSpeedPreset::Slow)
            ? tools3000::core::trWCstrFor(m_isChinese, L"慢速", L"Slow")
            : ((speedPreset == ScrollSpeedPreset::Fast)
                ? tools3000::core::trWCstrFor(m_isChinese, L"快速", L"Fast")
                : tools3000::core::trWCstrFor(m_isChinese, L"标准", L"Normal"));
        ID2D1Brush* speedFg = (speedPreset == ScrollSpeedPreset::Normal && !hov)
            ? m_dockTextSecondary.Get()
            : m_dockAccentBrush.Get();
        if (m_badgeFormat) {
            m_dockRenderTarget->DrawTextW(
                speedLabel.c_str(), static_cast<UINT32>(speedLabel.size()),
                m_badgeFormat.Get(), layout.speedBtnRect, speedFg, D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }

    // 3. 中央全景缩略卷轴视口（带圆角裁切 + 斜纹首尾暗幕 + 外凸不挡字剪刀双耳裁切线 + 越界回跳微胶囊）
    const D2D1_ROUNDED_RECT vpRR = D2D1::RoundedRect(layout.viewportRect, 8.0f * s, 8.0f * s);
    m_dockRenderTarget->FillRoundedRectangle(vpRR, m_dockViewportBg.Get());

    m_dockRenderTarget->PushAxisAlignedClip(layout.viewportRect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    if (m_dockBitmap) {
        m_dockRenderTarget->DrawBitmap(
            m_dockBitmap.Get(), layout.imageContentRect, 1.0f, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
    }

    // 被裁除区域加深暗幕 (0.62 alpha) + 轻量 45° 斜向虚线裁切纹
    auto drawCroppedMaskWithHatch = [&](const D2D1_RECT_F& maskRect) {
        if (maskRect.bottom <= maskRect.top + 0.5f || maskRect.right <= maskRect.left + 0.5f) return;
        const D2D1_RECT_F visRect = D2D1::RectF(
            maskRect.left,
            (std::max)(maskRect.top, layout.viewportRect.top),
            maskRect.right,
            (std::min)(maskRect.bottom, layout.viewportRect.bottom));
        if (visRect.bottom <= visRect.top + 0.5f) return;
        m_dockRenderTarget->FillRectangle(visRect, m_dockCropMaskBrush.Get());
        if (m_dockHatchBrush) {
            m_dockRenderTarget->PushAxisAlignedClip(visRect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            const float step = 11.0f * s;
            const float spanH = visRect.bottom - visRect.top;
            const float spanW = visRect.right - visRect.left;
            for (float d = -spanH; d < spanW + spanH; d += step) {
                m_dockRenderTarget->DrawLine(
                    D2D1::Point2F(visRect.left + d, visRect.bottom),
                    D2D1::Point2F(visRect.left + d + spanH, visRect.top),
                    m_dockHatchBrush.Get(), 1.0f * s, m_loupeDashStrokeStyle.Get());
            }
            m_dockRenderTarget->PopAxisAlignedClip();
        }
    };
    if (layout.topCropLineY > layout.imageContentRect.top + 0.5f) {
        drawCroppedMaskWithHatch(D2D1::RectF(
            layout.imageContentRect.left, layout.imageContentRect.top,
            layout.imageContentRect.right, layout.topCropLineY));
    }
    if (layout.bottomCropLineY < layout.imageContentRect.bottom - 0.5f) {
        drawCroppedMaskWithHatch(D2D1::RectF(
            layout.imageContentRect.left, layout.bottomCropLineY,
            layout.imageContentRect.right, layout.imageContentRect.bottom));
    }

    // 外凸不挡字双耳裁切抓手 + 全宽剪刀裁切线 + 紧凑像素裁切角标
    auto drawCropBar = [&](float lineY, const D2D1_RECT_F& handleRect, bool isTop, bool active, int trimmedPx) {
        const float lineStroke = active ? 2.4f * s : 1.9f * s;
        ID2D1Brush* lineBrush = active ? m_dockAccentHoverBrush.Get() : m_dockAccentBrush.Get();
        m_dockRenderTarget->DrawLine(
            D2D1::Point2F(layout.imageContentRect.left, lineY),
            D2D1::Point2F(layout.imageContentRect.right, lineY),
            lineBrush, lineStroke);
        const float endDotR = active ? 2.8f * s : 2.2f * s;
        m_dockRenderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(layout.imageContentRect.left + endDotR, lineY), endDotR, endDotR), lineBrush);
        m_dockRenderTarget->FillEllipse(D2D1::Ellipse(D2D1::Point2F(layout.imageContentRect.right - endDotR, lineY), endDotR, endDotR), lineBrush);

        const float expand = active ? 5.0f * s : 0.0f;
        const D2D1_RECT_F tabBox = D2D1::RectF(
            handleRect.left - expand, handleRect.top, handleRect.right + expand, handleRect.bottom);
        const D2D1_ROUNDED_RECT pill = D2D1::RoundedRect(tabBox, 6.0f * s, 6.0f * s);
        m_dockRenderTarget->FillRoundedRectangle(pill, lineBrush);
        // 靠裁切线侧做平整贴合边，视觉上明确呈现「向上/向外凸出、绝不压正文」的物理标签耳质感
        const float flatH = 4.5f * s;
        const D2D1_RECT_F flatEdge = isTop
            ? D2D1::RectF(tabBox.left, tabBox.bottom - flatH, tabBox.right, tabBox.bottom)
            : D2D1::RectF(tabBox.left, tabBox.top, tabBox.right, tabBox.top + flatH);
        m_dockRenderTarget->FillRectangle(flatEdge, lineBrush);

        const float midY = (tabBox.top + tabBox.bottom) * 0.5f;
        const float midX = (tabBox.left + tabBox.right) * 0.5f;
        // 左侧微剪刀 + 右侧双横握纹
        drawMiniScissorsIcon(m_dockRenderTarget.Get(), m_roundStrokeStyle.Get(),
                             midX - 13.0f * s, midY, 8.8f * s, m_dockHandleFill.Get(), s);
        const float gripL = midX - 2.0f * s;
        const float gripR = midX + 16.0f * s;
        m_dockRenderTarget->DrawLine(
            D2D1::Point2F(gripL, midY - 1.8f * s), D2D1::Point2F(gripR, midY - 1.8f * s),
            m_dockHandleFill.Get(), 1.35f * s, m_roundStrokeStyle.Get());
        m_dockRenderTarget->DrawLine(
            D2D1::Point2F(gripL, midY + 1.8f * s), D2D1::Point2F(gripR, midY + 1.8f * s),
            m_dockHandleFill.Get(), 1.35f * s, m_roundStrokeStyle.Get());

        // 拖动期间或已裁除且悬停时，在裁切线旁显示紧凑像素角标（如「裁顶 120px」/「裁底 86px」）
        if ((active && (m_dockDraggingHandle != 0 || trimmedPx > 0)) && m_badgeFormat && m_dockBadgeBg) {
            const std::wstring pxText = isTop
                ? tools3000::core::trFmtW(L"裁顶 {0}px", L"Top -{0}px", {std::to_wstring((std::max)(0, trimmedPx))})
                : tools3000::core::trFmtW(L"裁底 {0}px", L"Bottom -{0}px", {std::to_wstring((std::max)(0, trimmedPx))});
            const float txtW = measureTextWidth(pxText, m_badgeFormat.Get());
            const float bw = (std::min)(layout.imageContentRect.right - layout.imageContentRect.left - 8.0f * s, txtW + 12.0f * s);
            const float bh = 18.0f * s;
            const float bx1 = layout.imageContentRect.right - 4.0f * s;
            const float bx0 = bx1 - bw;
            // 角标摆在保留区相反侧（顶部裁切放上方、底部裁切放下方），若贴边空间不足则自动翻到安全可见高度
            float by0 = isTop ? (lineY - bh - 3.0f * s) : (lineY + 3.0f * s);
            if (by0 < layout.viewportRect.top + 3.0f * s) by0 = lineY + 4.0f * s;
            if (by0 + bh > layout.viewportRect.bottom - 3.0f * s) by0 = lineY - bh - 4.0f * s;
            const D2D1_RECT_F badgeRect = D2D1::RectF(bx0, by0, bx1, by0 + bh);
            m_dockRenderTarget->FillRoundedRectangle(D2D1::RoundedRect(badgeRect, 5.0f * s, 5.0f * s), m_dockBadgeBg.Get());
            m_dockRenderTarget->DrawTextW(
                pxText.c_str(), static_cast<UINT32>(pxText.size()),
                m_badgeFormat.Get(), badgeRect, m_dockHandleFill.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    };

    const bool topActive = (m_dockDraggingHandle == 1 || m_dockHovered == ScrollDockHitTarget::CropTopHandle);
    const bool botActive = (m_dockDraggingHandle == 2 || m_dockHovered == ScrollDockHitTarget::CropBottomHandle);
    const int topTrimmedPx = (std::max)(0, m_dockCropTopRow);
    const int botTrimmedPx = (std::max)(0, fullH - effBottom);
    if (!isAutoScrolling || m_dockCropModified || topActive || botActive) {
        if (!layout.topCropOutOfView) {
            drawCropBar(layout.topCropLineY, layout.topHandleRect, true, topActive, topTrimmedPx);
        }
        if (!layout.bottomCropOutOfView) {
            drawCropBar(layout.bottomCropLineY, layout.bottomHandleRect, false, botActive, botTrimmedPx);
        }
    } else {
        // 自动滚动进行态：底部前沿柔和扫描高光线，提示正在实时生长
        m_dockRenderTarget->DrawLine(
            D2D1::Point2F(layout.imageContentRect.left, layout.imageContentRect.bottom - 1.0f),
            D2D1::Point2F(layout.imageContentRect.right, layout.imageContentRect.bottom - 1.0f),
            m_dockAccentBrush.Get(), 2.2f * s);
    }

    // 越界吸顶/吸底悬浮一键回跳微胶囊（彻底解决超长图滚下去摸不到顶柄 / 滚上去摸不到底柄）
    auto drawJumpPill = [&](const D2D1_RECT_F& pillRect, bool isTopPill, bool hovered) {
        const D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(pillRect, 12.0f * s, 12.0f * s);
        m_dockRenderTarget->FillRoundedRectangle(
            rr, hovered ? m_dockJumpPillHoverBg.Get() : m_dockJumpPillBg.Get());
        m_dockRenderTarget->DrawRoundedRectangle(rr, m_dockAccentBrush.Get(), 1.0f * s);

        const std::wstring label = isTopPill
            ? tools3000::core::trWCstrFor(m_isChinese, L"顶部裁切 · 回到头部", L"Top crop · Jump up")
            : tools3000::core::trWCstrFor(m_isChinese, L"底部裁切 · 回到尾部", L"Bottom crop · Jump down");
        const float midY = (pillRect.top + pillRect.bottom) * 0.5f;
        const float iconSz = 11.0f * s;
        const float iconCx = pillRect.left + 13.0f * s;
        drawMiniVerticalArrowIcon(
            m_dockRenderTarget.Get(), m_roundStrokeStyle.Get(),
            iconCx, midY, iconSz, isTopPill, m_dockAccentBrush.Get(), s);
        if (m_badgeFormat) {
            const D2D1_RECT_F txtRect = D2D1::RectF(
                pillRect.left + 21.0f * s, pillRect.top,
                (std::max)(pillRect.left + 24.0f * s, pillRect.right - 8.0f * s), pillRect.bottom);
            m_dockRenderTarget->DrawTextW(
                label.c_str(), static_cast<UINT32>(label.size()),
                m_badgeFormat.Get(), txtRect, m_dockHandleFill.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    };
    if (!isAutoScrolling || m_dockCropModified) {
        if (layout.topCropOutOfView && m_dockDraggingHandle != 1) {
            drawJumpPill(layout.jumpToTopRect, true, m_dockHovered == ScrollDockHitTarget::JumpToTopCrop);
        }
        if (layout.bottomCropOutOfView && m_dockDraggingHandle != 2) {
            drawJumpPill(layout.jumpToBottomRect, false, m_dockHovered == ScrollDockHitTarget::JumpToBottomCrop);
        }
    }

    // 超长胶片右侧精致 3.5px 圆角滚动条（淡轨 + 滑块）
    if (layout.maxScrollPx > 1.0f) {
        const float sbW = 3.5f * s;
        const float sbRight = layout.viewportRect.right - 2.2f * s;
        const float sbLeft = sbRight - sbW;
        const float trackTop = layout.viewportRect.top + 6.0f * s;
        const float trackH = (std::max)(20.0f, (layout.viewportRect.bottom - layout.viewportRect.top) - 12.0f * s);
        if (m_dockScrollTrackBrush) {
            m_dockRenderTarget->FillRoundedRectangle(
                D2D1::RoundedRect(D2D1::RectF(sbLeft, trackTop, sbRight, trackTop + trackH), sbW * 0.5f, sbW * 0.5f),
                m_dockScrollTrackBrush.Get());
        }
        const float thumbRatio = std::clamp(trackH / (std::max)(1.0f, layout.contentHeightPx), 0.12f, 1.0f);
        const float thumbH = (std::max)(18.0f * s, trackH * thumbRatio);
        const float thumbY = trackTop + (trackH - thumbH) * (layout.clampedScrollPx / layout.maxScrollPx);
        const D2D1_ROUNDED_RECT sb = D2D1::RoundedRect(
            D2D1::RectF(sbLeft, thumbY, sbRight, thumbY + thumbH), sbW * 0.5f, sbW * 0.5f);
        m_dockRenderTarget->FillRoundedRectangle(sb, m_dockAccentBrush.Get());
    }
    m_dockRenderTarget->PopAxisAlignedClip();
    m_dockRenderTarget->DrawRoundedRectangle(vpRR, m_dockPanelBorder.Get(), 1.0f);

    // 4. 底部 2x2 精工直达动作网格: [0]=复制(主色), [1]=贴图, [2]=保存, [3]=标注
    const std::array<ScrollDockHitTarget, 4> targets = {
        ScrollDockHitTarget::ActionCopy,
        ScrollDockHitTarget::ActionPin,
        ScrollDockHitTarget::ActionSave,
        ScrollDockHitTarget::ActionAnnotate,
    };
    const std::array<std::wstring, 4> labels = {
        tools3000::core::trWCstrFor(m_isChinese, L"复制", L"Copy"),
        tools3000::core::trWCstrFor(m_isChinese, L"贴图", L"Pin"),
        tools3000::core::trWCstrFor(m_isChinese, L"保存", L"Save"),
        tools3000::core::trWCstrFor(m_isChinese, L"标注", L"Annotate"),
    };

    for (std::size_t i = 0; i < 4; ++i) {
        const D2D1_RECT_F& btnRect = layout.actionRects[i];
        const bool isPrimary = (i == 0);
        const bool hov = (m_dockHovered == targets[i]);
        const bool prs = (m_dockPressed == targets[i]);
        const D2D1_ROUNDED_RECT rr = D2D1::RoundedRect(btnRect, 7.5f * s, 7.5f * s);

        ID2D1Brush* fillBrush = isPrimary
            ? (hov ? m_dockAccentHoverBrush.Get() : m_dockAccentBrush.Get())
            : (prs ? m_dockBtnPressBg.Get() : (hov ? m_dockBtnHoverBg.Get() : m_dockBtnBg.Get()));
        ID2D1Brush* fgBrush = isPrimary ? m_dockTextOnPrimary.Get() : m_dockTextPrimary.Get();

        m_dockRenderTarget->FillRoundedRectangle(rr, fillBrush);
        if (!isPrimary) {
            m_dockRenderTarget->DrawRoundedRectangle(rr, m_dockPanelBorder.Get(), 0.8f);
        }

        const float iconSz = 13.5f * s;
        const float gap = 5.0f * s;
        const float textW = measureTextWidth(labels[i], m_btnLabelFormat.Get());
        const float contentW = iconSz + gap + textW;
        const float startX = btnRect.left + (std::max)(6.0f * s, ((btnRect.right - btnRect.left) - contentW) * 0.5f);
        const float midY = (btnRect.top + btnRect.bottom) * 0.5f;
        const D2D1_RECT_F iconBox = D2D1::RectF(startX, midY - iconSz * 0.5f, startX + iconSz, midY + iconSz * 0.5f);
        drawDockActionVectorIcon(m_dockRenderTarget.Get(), m_roundStrokeStyle.Get(),
                                 static_cast<int>(i), iconBox, fgBrush, s);

        const D2D1_RECT_F lblRect = D2D1::RectF(
            iconBox.right + gap, btnRect.top,
            (std::max)(iconBox.right + gap + 8.0f * s, btnRect.right - 4.0f * s), btnRect.bottom);
        if (m_btnLabelFormat) {
            m_dockRenderTarget->DrawTextW(
                labels[i].c_str(), static_cast<UINT32>(labels[i].size()),
                m_btnLabelFormat.Get(), lblRect, fgBrush);
        }
    }

    const HRESULT hr = m_dockRenderTarget->EndDraw();
    if (hr == D2DERR_RECREATE_TARGET || hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
        handleDockTargetDeviceLost();
    } else {
        m_dockDirty = false;
    }
}

void ScrollCaptureOverlay::executeDockAction(ScrollDockHitTarget target) {
    const bool isLocalControl =
        target == ScrollDockHitTarget::ResetCrop ||
        target == ScrollDockHitTarget::CycleSpeed ||
        target == ScrollDockHitTarget::UndoSegment ||
        target == ScrollDockHitTarget::JumpToTopCrop ||
        target == ScrollDockHitTarget::JumpToBottomCrop;
    if (m_finishRequested && !isLocalControl) {
        return;
    }
    switch (target) {
        case ScrollDockHitTarget::ResetCrop:
            m_dockCropTopRow = 0;
            m_dockCropBottomRow = m_dockFullImgH;
            m_dockCropModified = false;
            ScrollCapture::instance().setPendingCropRows(0, 0);
            m_dockDirty = true;
            renderDock(true);
            break;
        case ScrollDockHitTarget::CycleSpeed:
            ScrollCapture::instance().cycleScrollSpeed();
            m_dockDirty = true;
            renderDock(true);
            break;
        case ScrollDockHitTarget::UndoSegment:
            if (ScrollCapture::instance().undoLastSegment()) {
                syncPauseHotkeyWithRuntimeState();
                syncFilmstripFromEngine();
                renderControlBar(true);
                m_dockDirty = true;
                renderDock(true);
            }
            break;
        case ScrollDockHitTarget::JumpToTopCrop:
            m_dockAutoFollowBottom = false;
            m_dockScrollOffsetPx = computeDockScrollToRevealRow(
                m_dockCropTopRow, m_dockFullImgH, m_lastDockLayout, true, false);
            m_dockDirty = true;
            renderDock(true);
            break;
        case ScrollDockHitTarget::JumpToBottomCrop: {
            const int effBottom = (m_dockCropBottomRow > 0 && m_dockCropBottomRow <= m_dockFullImgH)
                ? m_dockCropBottomRow : m_dockFullImgH;
            m_dockScrollOffsetPx = computeDockScrollToRevealRow(
                effBottom, m_dockFullImgH, m_lastDockLayout, false, true);
            m_dockAutoFollowBottom = (effBottom >= m_dockFullImgH &&
                                      m_dockScrollOffsetPx >= m_lastDockLayout.maxScrollPx - 4.0f * m_dpiScale);
            m_dockDirty = true;
            renderDock(true);
            break;
        }
        case ScrollDockHitTarget::ActionCopy:
            m_finishRequested = true;
            ScrollCapture::instance().requestFinish(ScrollFinishAction::Copy);
            break;
        case ScrollDockHitTarget::ActionPin:
            m_finishRequested = true;
            ScrollCapture::instance().requestFinish(ScrollFinishAction::Pin);
            break;
        case ScrollDockHitTarget::ActionSave:
            m_finishRequested = true;
            ScrollCapture::instance().requestFinish(ScrollFinishAction::SaveAs);
            break;
        case ScrollDockHitTarget::ActionAnnotate:
            m_finishRequested = true;
            ScrollCapture::instance().requestFinish(ScrollFinishAction::Annotate);
            break;
        default:
            break;
    }
}

void ScrollCaptureOverlay::startDockAutoScrollTimer() noexcept {
    if (!m_dockHwnd || m_dockAutoScrollTimerActive) return;
    if (SetTimer(m_dockHwnd, kTimerIdDockAutoScroll, kDockAutoScrollIntervalMs, nullptr) != 0) {
        m_dockAutoScrollTimerActive = true;
    }
}

void ScrollCaptureOverlay::stopDockAutoScrollTimer() noexcept {
    if (m_dockHwnd && m_dockAutoScrollTimerActive) {
        KillTimer(m_dockHwnd, kTimerIdDockAutoScroll);
    }
    m_dockAutoScrollTimerActive = false;
}

void ScrollCaptureOverlay::applyDockCropDragAtY(float clientY) {
    if (m_dockDraggingHandle == 0 || m_dockFullImgH <= 0) return;
    const int effBottom = (m_dockCropBottomRow > 0 && m_dockCropBottomRow <= m_dockFullImgH)
        ? m_dockCropBottomRow : m_dockFullImgH;
    const auto activeLayout = computeScrollDockLayout(
        m_lastDockLayout.panelW, m_lastDockLayout.panelH,
        m_dockFullImgW, m_dockFullImgH,
        m_dockCropTopRow, effBottom, m_dockScrollOffsetPx, m_dockCropModified, m_dpiScale,
        ScrollCapture::instance().canUndoLastSegment());
    const auto nextCrop = applyDockCropDrag(
        m_dockDraggingHandle, clientY, activeLayout,
        m_dockFullImgW, m_dockFullImgH,
        m_dockCropTopRow, m_dockCropBottomRow);
    m_dockCropTopRow = nextCrop.topRow;
    m_dockCropBottomRow = nextCrop.bottomRow;
    m_dockCropModified = nextCrop.isModified(m_dockFullImgW, m_dockFullImgH);
    ScrollCapture::instance().setPendingCropRows(m_dockCropTopRow, m_dockCropBottomRow);
    m_dockDirty = true;
    renderDock(true);
    updateAndRenderCutLoupe();
}

void ScrollCaptureOverlay::handleDockAutoScrollTick() {
    if (m_dockDraggingHandle == 0 || !m_dockHwnd || m_dockFullImgH <= 0) {
        stopDockAutoScrollTimer();
        return;
    }
    POINT curPt{};
    float curY = m_dockLastDragClientY;
    if (GetCursorPos(&curPt) && ScreenToClient(m_dockHwnd, &curPt)) {
        curY = static_cast<float>(curPt.y);
        m_dockLastDragClientY = curY;
    }
    const float step = computeDockAutoScrollStepPx(curY, m_lastDockLayout.viewportRect, m_dpiScale);
    if (std::fabs(step) < 0.01f) {
        stopDockAutoScrollTimer();
        return;
    }
    const float prevOffset = m_dockScrollOffsetPx;
    m_dockScrollOffsetPx = std::clamp(m_dockScrollOffsetPx + step, 0.0f, m_lastDockLayout.maxScrollPx);
    m_dockAutoFollowBottom = false;
    if (std::fabs(m_dockScrollOffsetPx - prevOffset) < 0.01f) {
        stopDockAutoScrollTimer();
        return;
    }
    applyDockCropDragAtY(curY);
}

bool ScrollCaptureOverlay::ensureCutLoupeWindow() {
    if (m_loupeHwnd) return true;
    HINSTANCE hInst = GetModuleHandleW(nullptr);
    WNDCLASSEXW wcex{sizeof(WNDCLASSEXW)};
    wcex.style = CS_HREDRAW | CS_VREDRAW;
    wcex.lpfnWndProc = loupeWndProc;
    wcex.hInstance = hInst;
    wcex.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wcex.lpszClassName = kCutLoupeClassName;
    RegisterClassExW(&wcex);

    m_loupeHwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kCutLoupeClassName,
        L"Scroll Cut Loupe",
        WS_POPUP,
        0, 0, 1, 1,
        nullptr, nullptr, hInst, nullptr);
    if (!m_loupeHwnd) return false;

    SetPropW(m_loupeHwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    const BOOL disableTransitions = TRUE;
    DwmSetWindowAttribute(m_loupeHwnd, DWMWA_TRANSITIONS_FORCEDISABLED,
                          &disableTransitions, sizeof(disableTransitions));
    SetLayeredWindowAttributes(m_loupeHwnd, 0, 252, LWA_ALPHA);
    // 硬件层 100% 剔除出截屏抓帧，彻底杜绝自污染
    m_loupeCaptureExcluded = tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_loupeHwnd, true);
    return true;
}

void ScrollCaptureOverlay::hideCutLoupe() noexcept {
    if (m_loupeHwnd && m_loupeVisible) {
        ShowWindow(m_loupeHwnd, SW_HIDE);
    }
    m_loupeVisible = false;
    // 松手瞬间立即释放 GPU 切片临时位图，绝不闲置占显存
    m_loupeSliceBitmap.Reset();
}

void ScrollCaptureOverlay::destroyCutLoupe() noexcept {
    hideCutLoupe();
    handleLoupeTargetDeviceLost();
    if (m_loupeHwnd) {
        DestroyWindow(m_loupeHwnd);
        m_loupeHwnd = nullptr;
    }
    m_loupeCaptureExcluded = false;
}

void ScrollCaptureOverlay::updateAndRenderCutLoupe() {
    if (m_dockDraggingHandle == 0 || !m_dockVisible || !m_dockHwnd || m_dockFullImgH <= 0) {
        hideCutLoupe();
        return;
    }
    if (!ensureCutLoupeWindow()) return;
    if (!m_d2dFactory && !createResources()) return;

    const float s = m_dpiScale;
    const int loupeW = (std::max)(240, static_cast<int>(std::lround(380.0f * s)));
    const int loupeH = (std::max)(96, static_cast<int>(std::lround(126.0f * s)));

    RECT dockScreen{};
    {
        std::lock_guard<std::mutex> lock(m_controlRectMutex);
        dockScreen = m_dockScreenRect;
    }
    if (dockScreen.right <= dockScreen.left || dockScreen.bottom <= dockScreen.top) {
        GetWindowRect(m_dockHwnd, &dockScreen);
    }
    const POINT dockCenter{(dockScreen.left + dockScreen.right) / 2,
                           (dockScreen.top + dockScreen.bottom) / 2};
    const HMONITOR mon = MonitorFromPoint(dockCenter, MONITOR_DEFAULTTONEAREST);
    const RECT work = tools3000::core::dpi::workArea(mon);

    const bool isTopDrag = (m_dockDraggingHandle == 1);
    const int effBottom = (m_dockCropBottomRow > 0 && m_dockCropBottomRow <= m_dockFullImgH)
        ? m_dockCropBottomRow : m_dockFullImgH;
    const int cutRow = isTopDrag ? m_dockCropTopRow : effBottom;
    const float rawCutY = isTopDrag ? m_lastDockLayout.topCropLineY : m_lastDockLayout.bottomCropLineY;
    const float clampedCutY = std::clamp(rawCutY, m_lastDockLayout.viewportRect.top, m_lastDockLayout.viewportRect.bottom);
    const RECT placed = computeCutLoupePlacement(dockScreen, clampedCutY, work, loupeW, loupeH, s);

    const int placedW = (std::max)(1, static_cast<int>(placed.right - placed.left));
    const int placedH = (std::max)(1, static_cast<int>(placed.bottom - placed.top));
    SetWindowPos(m_loupeHwnd, HWND_TOPMOST, placed.left, placed.top, placedW, placedH,
                 SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    tools3000::core::WinUtils::applyUniversalRoundedCorners(
        m_loupeHwnd, placedW, placedH, static_cast<int>(std::lround(12.0f * s)));
    if (!m_loupeVisible) {
        ShowWindow(m_loupeHwnd, SW_SHOWNA);
        SetWindowPos(m_loupeHwnd, HWND_TOPMOST, 0, 0, 0, 0,
                     SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        m_loupeVisible = true;
    }

    if (!m_loupeRenderTarget) {
        D2D1_RENDER_TARGET_PROPERTIES rtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE),
            96.0f, 96.0f);
        D2D1_HWND_RENDER_TARGET_PROPERTIES hwndProps = D2D1::HwndRenderTargetProperties(
            m_loupeHwnd, D2D1::SizeU(static_cast<UINT32>(placedW), static_cast<UINT32>(placedH)));
        if (FAILED(m_d2dFactory->CreateHwndRenderTarget(rtProps, hwndProps, &m_loupeRenderTarget)) || !m_loupeRenderTarget) {
            return;
        }
        m_loupeRenderTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
    } else {
        const auto curSz = m_loupeRenderTarget->GetPixelSize();
        if (curSz.width != static_cast<UINT32>(placedW) || curSz.height != static_cast<UINT32>(placedH)) {
            m_loupeRenderTarget->Resize(D2D1::SizeU(static_cast<UINT32>(placedW), static_cast<UINT32>(placedH)));
        }
    }

    const float pad = 4.0f * s;
    const D2D1_RECT_F contentRect = D2D1::RectF(pad, pad, static_cast<float>(placedW) - pad, static_cast<float>(placedH) - pad);
    const float contentW = (std::max)(16.0f, contentRect.right - contentRect.left);
    const float contentH = (std::max)(16.0f, contentRect.bottom - contentRect.top);
    const float midY = (contentRect.top + contentRect.bottom) * 0.5f;

    // 计算高清晰度采样比例：窄/中等图 1:1 或整宽等比，超宽网页保持 >= 0.62x 高清字形并自动对准正文列区
    const int refFullW = (std::max)(1, m_dockFullImgW);
    const float fitScale = contentW / static_cast<float>(refFullW);
    const float effScale = (refFullW <= static_cast<int>(std::lround(contentW)))
        ? 1.0f
        : ((fitScale >= 0.55f) ? fitScale : 0.62f);
    const int halfBandRows = std::clamp(
        static_cast<int>(std::ceil((contentH * 0.5f) / (std::max)(0.25f, effScale))) + 2, 24, 160);

    cv::Mat sliceBgra;
    int sliceStartRow = 0;
    int srcFullW = 0;
    int srcFullH = 0;
    bool gotSourceSlice = ScrollCapture::instance().copySourceBandAroundRow(
        cutRow, halfBandRows, sliceBgra, sliceStartRow, &srcFullW, &srcFullH);

    // 离线单测/降级兜底：若引擎暂无分段数据，则按比例从胶片图切片保证放大带永不空黑
    float rowToPixelScaleY = effScale;
    float pixelScaleX = effScale;
    int sliceRefCutRow = cutRow;
    if (!gotSourceSlice) {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (!m_dockFilmstripBgra.empty() && m_dockFullImgH > 0) {
            const float thumbRatioY = static_cast<float>(m_dockFilmstripBgra.rows) / static_cast<float>(m_dockFullImgH);
            const int thumbCut = std::clamp(static_cast<int>(std::lround(cutRow * thumbRatioY)), 0, m_dockFilmstripBgra.rows);
            const int thumbHalf = (std::max)(12, static_cast<int>(std::lround(halfBandRows * thumbRatioY)));
            const auto range = computeCutLoupeSliceRange(thumbCut, m_dockFilmstripBgra.rows, thumbHalf);
            if (range.srcBottomRow > range.srcTopRow) {
                sliceBgra = m_dockFilmstripBgra.rowRange(range.srcTopRow, range.srcBottomRow).clone();
                sliceStartRow = range.srcTopRow;
                sliceRefCutRow = thumbCut;
                pixelScaleX = contentW / static_cast<float>((std::max)(1, sliceBgra.cols));
                rowToPixelScaleY = (contentH * 0.5f) / static_cast<float>((std::max)(1, thumbHalf));
                gotSourceSlice = true;
            }
        }
    }

    int cropSrcX = 0;
    int cropSrcW = sliceBgra.cols;
    if (gotSourceSlice && !sliceBgra.empty()) {
        if (sliceBgra.cols > static_cast<int>(std::ceil(contentW / (std::max)(0.25f, pixelScaleX))) + 2) {
            cropSrcW = std::clamp(static_cast<int>(std::lround(contentW / (std::max)(0.25f, pixelScaleX))), 1, sliceBgra.cols);
            cropSrcX = pickHighInformationHorizOffset(sliceBgra, cropSrcW);
        }
        cv::Mat uploadMat = (cropSrcX == 0 && cropSrcW == sliceBgra.cols && sliceBgra.isContinuous())
            ? sliceBgra
            : sliceBgra(cv::Rect(cropSrcX, 0, cropSrcW, sliceBgra.rows)).clone();

        const D2D1_SIZE_U needSz = D2D1::SizeU(static_cast<UINT32>(uploadMat.cols), static_cast<UINT32>(uploadMat.rows));
        if (!m_loupeSliceBitmap ||
            m_loupeSliceBitmap->GetPixelSize().width != needSz.width ||
            m_loupeSliceBitmap->GetPixelSize().height != needSz.height) {
            m_loupeSliceBitmap.Reset();
            D2D1_BITMAP_PROPERTIES bmpProps = D2D1::BitmapProperties(
                D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
            m_loupeRenderTarget->CreateBitmap(
                needSz, uploadMat.data, static_cast<UINT32>(uploadMat.step), &bmpProps, &m_loupeSliceBitmap);
        } else {
            const D2D1_RECT_U dstU = D2D1::RectU(0, 0, needSz.width, needSz.height);
            m_loupeSliceBitmap->CopyFromMemory(&dstU, uploadMat.data, static_cast<UINT32>(uploadMat.step));
        }
    } else {
        m_loupeSliceBitmap.Reset();
    }

    const auto pal = FloatingGlassBar::resolveThemePalette();
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> bgBr, borderBr, dimBr, cutRedBr, cutShadowBr, trimBadgeBr, keepBadgeBr, whiteBr;
    m_loupeRenderTarget->CreateSolidColorBrush(D2D1::ColorF(0.06f, 0.08f, 0.12f, 1.0f), &bgBr);
    m_loupeRenderTarget->CreateSolidColorBrush(pal.accent, &borderBr);
    m_loupeRenderTarget->CreateSolidColorBrush(D2D1::ColorF(0.03f, 0.05f, 0.09f, 0.55f), &dimBr);
    m_loupeRenderTarget->CreateSolidColorBrush(D2D1::ColorF(244.0f / 255.0f, 63.0f / 255.0f, 94.0f / 255.0f, 1.0f), &cutRedBr);
    m_loupeRenderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.72f), &cutShadowBr);
    m_loupeRenderTarget->CreateSolidColorBrush(D2D1::ColorF(0.62f, 0.12f, 0.22f, 0.90f), &trimBadgeBr);
    m_loupeRenderTarget->CreateSolidColorBrush(D2D1::ColorF(0.06f, 0.55f, 0.36f, 0.90f), &keepBadgeBr);
    m_loupeRenderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.98f), &whiteBr);

    m_loupeRenderTarget->BeginDraw();
    m_loupeRenderTarget->Clear(D2D1::ColorF(0.06f, 0.08f, 0.12f, 1.0f));
    if (bgBr) {
        m_loupeRenderTarget->FillRectangle(D2D1::RectF(0.0f, 0.0f, static_cast<float>(placedW), static_cast<float>(placedH)), bgBr.Get());
    }

    m_loupeRenderTarget->PushAxisAlignedClip(contentRect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
    if (m_loupeSliceBitmap) {
        const auto bmpSz = m_loupeSliceBitmap->GetPixelSize();
        const float drawW = (std::min)(contentW, static_cast<float>(bmpSz.width) * pixelScaleX);
        const float drawX = contentRect.left + (contentW - drawW) * 0.5f;
        const float drawTopY = midY + static_cast<float>(sliceStartRow - sliceRefCutRow) * rowToPixelScaleY;
        const float drawH = static_cast<float>(bmpSz.height) * rowToPixelScaleY;
        const D2D1_RECT_F dstRect = D2D1::RectF(drawX, drawTopY, drawX + drawW, drawTopY + drawH);
        m_loupeRenderTarget->DrawBitmap(m_loupeSliceBitmap.Get(), dstRect, 1.0f, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
    }

    // 被裁侧压 55% 半透明暗幕；保留侧 100% 锐利清亮
    const D2D1_RECT_F trimHalfRect = isTopDrag
        ? D2D1::RectF(contentRect.left, contentRect.top, contentRect.right, midY)
        : D2D1::RectF(contentRect.left, midY, contentRect.right, contentRect.bottom);
    if (dimBr) {
        m_loupeRenderTarget->FillRectangle(trimHalfRect, dimBr.Get());
    }

    // 正中央鲜明水平裁切红虚线（先深色托底再珊瑚红虚线，白底/红底皆刀锋清晰）
    if (cutShadowBr) {
        m_loupeRenderTarget->DrawLine(
            D2D1::Point2F(contentRect.left, midY), D2D1::Point2F(contentRect.right, midY),
            cutShadowBr.Get(), 3.2f * s);
    }
    if (cutRedBr) {
        m_loupeRenderTarget->DrawLine(
            D2D1::Point2F(contentRect.left, midY), D2D1::Point2F(contentRect.right, midY),
            cutRedBr.Get(), 2.0f * s, m_loupeDashStrokeStyle.Get());
    }

    // 被裁侧 / 保留侧紧凑徽章
    if (m_badgeFormat && whiteBr) {
        const int trimmedPx = isTopDrag
            ? (std::max)(0, m_dockCropTopRow)
            : (std::max)(0, m_dockFullImgH - effBottom);
        const std::wstring trimText = std::wstring(tools3000::core::trWCstrFor(m_isChinese, L"裁去", L"Trim")) +
                                      L" \u00B7 " + std::to_wstring(trimmedPx) + L"px";
        const std::wstring keepText = tools3000::core::trWCstrFor(m_isChinese, L"保留", L"Keep");

        const float badgeH = 19.0f * s;
        const float badgeInset = 6.0f * s;
        const float trimW = (std::min)(contentW * 0.60f, measureTextWidth(trimText, m_badgeFormat.Get()) + 14.0f * s);
        const float keepW = (std::min)(contentW * 0.40f, measureTextWidth(keepText, m_badgeFormat.Get()) + 14.0f * s);

        const D2D1_RECT_F trimBadgeRect = isTopDrag
            ? D2D1::RectF(contentRect.left + badgeInset, contentRect.top + badgeInset,
                          contentRect.left + badgeInset + trimW, contentRect.top + badgeInset + badgeH)
            : D2D1::RectF(contentRect.left + badgeInset, contentRect.bottom - badgeInset - badgeH,
                          contentRect.left + badgeInset + trimW, contentRect.bottom - badgeInset);
        const D2D1_RECT_F keepBadgeRect = isTopDrag
            ? D2D1::RectF(contentRect.left + badgeInset, contentRect.bottom - badgeInset - badgeH,
                          contentRect.left + badgeInset + keepW, contentRect.bottom - badgeInset)
            : D2D1::RectF(contentRect.left + badgeInset, contentRect.top + badgeInset,
                          contentRect.left + badgeInset + keepW, contentRect.top + badgeInset + badgeH);

        if (trimBadgeBr) {
            m_loupeRenderTarget->FillRoundedRectangle(D2D1::RoundedRect(trimBadgeRect, 5.0f * s, 5.0f * s), trimBadgeBr.Get());
            m_loupeRenderTarget->DrawTextW(
                trimText.c_str(), static_cast<UINT32>(trimText.size()),
                m_badgeFormat.Get(), trimBadgeRect, whiteBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
        if (keepBadgeBr) {
            m_loupeRenderTarget->FillRoundedRectangle(D2D1::RoundedRect(keepBadgeRect, 5.0f * s, 5.0f * s), keepBadgeBr.Get());
            m_loupeRenderTarget->DrawTextW(
                keepText.c_str(), static_cast<UINT32>(keepText.size()),
                m_badgeFormat.Get(), keepBadgeRect, whiteBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
        }
    }
    m_loupeRenderTarget->PopAxisAlignedClip();

    if (borderBr) {
        const D2D1_ROUNDED_RECT outerRR = D2D1::RoundedRect(
            D2D1::RectF(0.75f, 0.75f, static_cast<float>(placedW) - 0.75f, static_cast<float>(placedH) - 0.75f),
            11.5f * s, 11.5f * s);
        m_loupeRenderTarget->DrawRoundedRectangle(outerRR, borderBr.Get(), 1.25f * s);
    }

    const HRESULT hr = m_loupeRenderTarget->EndDraw();
    if (hr == D2DERR_RECREATE_TARGET || hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
        handleLoupeTargetDeviceLost();
    }
}

LRESULT CALLBACK ScrollCaptureOverlay::loupeWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (msg == WM_ERASEBKGND) return 1;
    if (msg == WM_MOUSEACTIVATE) return MA_NOACTIVATE;
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

void ScrollCaptureOverlay::renderControlBar(bool forceRedraw) {
    if (!m_controlHwnd) return;
    if (!m_controlRenderTarget && !createResources()) return;

    const float s = m_dpiScale;
    const auto state = ScrollCapture::instance().runtimeState();
    const bool isPausedOrHold = (state == ScrollRuntimeState::PausedManual || state == ScrollRuntimeState::HoldAtBottom);
    const SIZE dims = ScrollCapture::instance().stitchedDimensions();
    const int frames = ScrollCapture::instance().currentFrameCount();

    D2D1_COLOR_F dotColor = D2D1::ColorF(0.13f, 0.80f, 0.42f, 1.0f);
    int pulseStep = 20;
    std::wstring statusText;
    const uint64_t nowBarTick = GetTickCount64();
    const uint64_t tooFastTick = ScrollCapture::instance().lastScrollTooFastTickMs();
    const bool isOverlapLost = ScrollCapture::instance().isOverlapLost();
    const bool isScrollTooFast =
        isOverlapLost ||
        (tooFastTick > 0 && nowBarTick >= tooFastTick && (nowBarTick - tooFastTick) < 1800);
    if (m_finishRequested) {
        dotColor = D2D1::ColorF(0.24f, 0.75f, 0.98f, 1.0f);
        statusText = m_isChinese ? L"正在生成长截图..." : L"Finalizing...";
    } else if (ScrollCapture::instance().isPanCapture()) {
        dotColor = D2D1::ColorF(0.24f, 0.75f, 0.98f, 1.0f);
        if (state == ScrollRuntimeState::HoldAtBottom) {
            statusText = tools3000::core::trWCstrFor(m_isChinese, L"达到上限 · 回车完成", L"Limit reached · Enter to finish");
        } else if (state == ScrollRuntimeState::PausedManual) {
            statusText = tools3000::core::trWCstrFor(m_isChinese, L"已暂停 · 点击继续", L"Paused · Click to resume");
        } else if (isScrollTooFast) {
            dotColor = D2D1::ColorF(0.96f, 0.62f, 0.04f, 1.0f);
            statusText = tools3000::core::trWCstrFor(m_isChinese, L"重叠不足 · 请移回上一处", L"Move back to the last view");
        } else if (ScrollCapture::instance().mode() == ScrollMode::Horizontal) {
            statusText = tools3000::core::trWCstrFor(m_isChinese, L"手动左右滚动 · 回车完成", L"Scroll sideways · Enter to finish");
        } else {
            statusText = tools3000::core::trWCstrFor(m_isChinese, L"手动平移 · 回车完成", L"Pan freely · Enter to finish");
        }
    } else if (isScrollTooFast) {
        dotColor = D2D1::ColorF(0.96f, 0.62f, 0.04f, 1.0f);
        statusText = tools3000::core::trWCstrFor(
            m_isChinese,
            L"滚动过快 · 请略微上滚自动续接",
            L"Scrolled too fast · Scroll up slightly to resume");
    } else if (state == ScrollRuntimeState::HoldAtBottom) {
        dotColor = D2D1::ColorF(0.98f, 0.65f, 0.10f, 1.0f);
        statusText = m_isChinese ? L"已停滚 · 回车裁切/完成" : L"Stopped · Enter to trim";
    } else if (state == ScrollRuntimeState::PausedManual) {
        dotColor = D2D1::ColorF(0.24f, 0.75f, 0.98f, 1.0f);
        if (ScrollCapture::instance().wasPausedByUserWheel() ||
            ScrollCapture::instance().mode() == ScrollMode::Manual) {
            statusText = m_isChinese ? L"手动滚动/方向键抓帧中 · 回车完成" : L"Manual scroll/keys · Enter to finish";
        } else {
            statusText = m_isChinese ? L"已暂停 · 回车裁切/完成" : L"Paused · Enter to trim";
        }
    } else {
        const float pulse = 0.65f + 0.35f * std::sin(static_cast<float>(nowBarTick % 1200) / 1200.0f * 6.28318f);
        pulseStep = static_cast<int>(std::lround(pulse * 12.0f));
        dotColor = D2D1::ColorF(0.13f, 0.82f, 0.44f, static_cast<float>(pulseStep) / 12.0f);
        statusText = m_isChinese ? L"正在自动滚动采集" : L"Auto scrolling";
    }

    wchar_t metricsBuf[96]{};
    if (dims.cx > 0 && dims.cy > 0) {
        const wchar_t* fmt = m_isChinese
            ? L"%d 帧 · %ld × %ld px"
            : (frames == 1 ? L"%d frame · %ld × %ld px" : L"%d frames · %ld × %ld px");
        std::swprintf(metricsBuf, 96, fmt, frames, dims.cx, dims.cy);
    } else {
        std::swprintf(metricsBuf, 96, m_isChinese ? L"准备采集中..." : L"Preparing...");
    }
    const std::wstring metricsStr(metricsBuf);

    // 1. 基于当前显示器可用宽度与 DirectWrite 实时测量构建自适应布局（超宽时自动两级紧凑降级）
    const POINT capCenter{(m_captureRect.left + m_captureRect.right) / 2,
                          (m_captureRect.top + m_captureRect.bottom) / 2};
    const HMONITOR mon = MonitorFromPoint(capCenter, MONITOR_DEFAULTTONEAREST);
    const RECT work = tools3000::core::dpi::workArea(mon);
    const int workWidth = static_cast<int>(work.right - work.left);

    // 按下按钮期间冻结按钮几何与窗口尺寸重排，避免 33ms 定时器文案或帧数变化把按钮从鼠标下方移走
    const auto snap = (m_pressedBtn != ControlButtonId::None && m_layoutCacheValid)
        ? m_cachedLayoutSnap
        : rebuildLayout(workWidth, statusText, metricsStr, isPausedOrHold);
    const int desiredW = snap.barWidth;
    const int desiredH = snap.barHeight;

    if (m_pressedBtn == ControlButtonId::None &&
        (m_desiredBarWidth != desiredW || m_desiredBarHeight != desiredH)) {
        m_desiredBarWidth = desiredW;
        m_desiredBarHeight = desiredH;
        updateControlPlacement(m_hasThumbRect ? &m_lastThumbScreenRect : nullptr);
        m_controlBarDirty = true;
    }

    if (!forceRedraw && !m_controlBarDirty &&
        m_lastRenderedState == state &&
        m_lastRenderedWorkWidth == workWidth &&
        m_lastRenderedPulseStep == pulseStep &&
        m_lastRenderedHoveredBtn == m_hoveredBtn &&
        m_lastRenderedPressedBtn == m_pressedBtn &&
        m_lastRenderedStatus == statusText &&
        m_lastRenderedMetrics == metricsStr) {
        return;
    }

    const float leftX = 14.0f * s;
    const float dotR = 4.2f * s;
    const float dotGap = 7.0f * s;
    const float dividerX = snap.dividerX;
    const float padL = 9.5f * s;
    const float iconSize = 15.0f * s;
    const float gapIconLabel = 5.5f * s;
    const float gapLabelKey = 7.5f * s;
    const float gapIconKey = 6.5f * s;

    RECT rc{};
    GetClientRect(m_controlHwnd, &rc);
    const int width = rc.right - rc.left;
    const int height = rc.bottom - rc.top;
    if (width <= 0 || height <= 0) return;

    const auto curTargetSize = m_controlRenderTarget->GetPixelSize();
    if (curTargetSize.width != static_cast<UINT32>(width) ||
        curTargetSize.height != static_cast<UINT32>(height)) {
        m_controlRenderTarget->Resize(D2D1::SizeU(static_cast<UINT32>(width), static_cast<UINT32>(height)));
    }

    m_controlRenderTarget->BeginDraw();

    const float w = static_cast<float>(width);
    const float h = static_cast<float>(height);
    const float radius = 14.0f * s;
    const auto pal = FloatingGlassBar::resolveThemePalette();
    const bool isDark = pal.isDark;

    // 统一使用 FloatingGlassBar 明暗自适应雪瓷磨砂 / 黑曜石瑞士浮岛底板（与截图/录屏条 100% 统一美学）
    FloatingGlassBar::drawGlassPanel(
        m_controlRenderTarget.Get(), D2D1::RectF(0.0f, 0.0f, w, h), radius, isDark, s);

    // 左侧状态与实时长图尺寸遥测区（上下双行清爽排布 + 呼吸光晕）
    const float topRowTop = 5.0f * s;
    const float topRowBot = h * 0.52f;
    const float botRowTop = h * 0.49f;
    const float botRowBot = h - 4.0f * s;
    const float dotCy = (topRowTop + topRowBot) * 0.5f;

    if (m_ctrlDotBrush) {
        D2D1_COLOR_F auraCol = dotColor;
        auraCol.a *= 0.24f;
        m_ctrlDotBrush->SetColor(auraCol);
        m_controlRenderTarget->FillEllipse(
            D2D1::Ellipse(D2D1::Point2F(leftX + dotR, dotCy), dotR * 1.95f, dotR * 1.95f),
            m_ctrlDotBrush.Get());
        m_ctrlDotBrush->SetColor(dotColor);
        m_controlRenderTarget->FillEllipse(
            D2D1::Ellipse(D2D1::Point2F(leftX + dotR, dotCy), dotR, dotR),
            m_ctrlDotBrush.Get());
    }

    if (m_ctrlTextPrimary) m_ctrlTextPrimary->SetColor(pal.textPrimary);
    if (m_ctrlTextSecondary) m_ctrlTextSecondary->SetColor(pal.textSecondary);
    if (m_ctrlTextOnPrimary) m_ctrlTextOnPrimary->SetColor(pal.onAccent);
    if (m_ctrlDangerIconBrush) m_ctrlDangerIconBrush->SetColor(pal.dangerText);
    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> ctrlIconDef, ctrlIconHov;
    m_controlRenderTarget->CreateSolidColorBrush(pal.iconDefault, ctrlIconDef.GetAddressOf());
    m_controlRenderTarget->CreateSolidColorBrush(pal.iconHover, ctrlIconHov.GetAddressOf());

    const D2D1_RECT_F statusRect = D2D1::RectF(
        leftX + dotR * 2.0f + dotGap, topRowTop,
        (std::max)(leftX + dotR * 2.0f + dotGap, dividerX - 8.0f * s), topRowBot);
    if (m_ctrlTextPrimary) {
        m_controlRenderTarget->DrawTextW(
            statusText.c_str(), static_cast<UINT32>(statusText.size()),
            m_statusFormat.Get(), statusRect, m_ctrlTextPrimary.Get(),
            D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    const D2D1_RECT_F metricsRect = D2D1::RectF(
        leftX, botRowTop, (std::max)(leftX, dividerX - 8.0f * s), botRowBot);
    if (m_ctrlTextSecondary) {
        m_controlRenderTarget->DrawTextW(
            metricsStr.c_str(), static_cast<UINT32>(metricsStr.size()),
            m_metricsFormat.Get(), metricsRect, m_ctrlTextSecondary.Get(),
            D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }

    FloatingGlassBar::drawSeparator(
        m_controlRenderTarget.Get(), dividerX, 9.0f * s, h - 9.0f * s, 1.0f, isDark);

    // 右侧 5 枚交互式控制按钮：同心圆角 8.5px * s，无多余硬框，与截图/录屏条视觉浑然一体
    const float btnRadius = 8.5f * s;
    const float keyPillH = 18.0f * s;
    static constexpr std::array<ControlButtonId, 6> kBtnIds = {
        ControlButtonId::TogglePause,
        ControlButtonId::Pin,
        ControlButtonId::SaveAs,
        ControlButtonId::Cancel,
        ControlButtonId::Confirm,
        ControlButtonId::Shortcuts
    };

    for (std::size_t i = 0; i < kBtnIds.size(); ++i) {
        const ControlButtonId btnId = kBtnIds[i];
        const D2D1_RECT_F bRect = snap.buttonRects[i];
        const std::wstring& btnLabel = snap.labels[i];
        const std::wstring& btnKeycap = snap.keycaps[i];
        const float lblMeasuredW = snap.labelMeasuredWidths[i];
        const float keyPillW = snap.keyPillWidths[i];
        const bool isPrimary = (btnId == ControlButtonId::Confirm);
        const bool isDanger = (btnId == ControlButtonId::Cancel);

        const bool hovered = (m_hoveredBtn == btnId);
        const bool pressed = (m_pressedBtn == btnId);
        FloatingGlassBar::drawButtonPill(
            m_controlRenderTarget.Get(), bRect, btnRadius,
            hovered || pressed, pressed && !isPrimary && !isDanger,
            isDanger, isPrimary, 1.0f, isDark);

        const float midY = (bRect.top + bRect.bottom) * 0.5f;
        const bool iconOnly = btnLabel.empty() && btnKeycap.empty();
        const float iconLeft = iconOnly
            ? ((bRect.left + bRect.right - iconSize) * 0.5f)
            : (bRect.left + padL);
        const D2D1_RECT_F iconBox = D2D1::RectF(
            iconLeft, midY - iconSize * 0.5f, iconLeft + iconSize, midY + iconSize * 0.5f);

        ID2D1Brush* btnContentBrush = isPrimary
            ? m_ctrlTextOnPrimary.Get()
            : ((isDanger && hovered) ? m_ctrlDangerIconBrush.Get()
                : (hovered && ctrlIconHov) ? ctrlIconHov.Get()
                : (ctrlIconDef ? ctrlIconDef.Get() : m_ctrlTextPrimary.Get()));

        if (btnContentBrush && btnId==ControlButtonId::Shortcuts) {
            const float cx = (bRect.left+bRect.right)*.5f;
            for (int k=-1;k<=1;++k)
                m_controlRenderTarget->FillEllipse(D2D1::Ellipse({cx+k*5.f*s,midY},1.35f*s,1.35f*s),btnContentBrush);
        } else if (btnContentBrush) {
            drawControlVectorIcon(
                m_controlRenderTarget.Get(), m_d2dFactory.Get(), m_roundStrokeStyle.Get(),
                static_cast<int>(i), isPausedOrHold, iconBox, btnContentBrush, s);
        }

        float keyLeft = iconBox.right + gapIconKey;
        if (!btnLabel.empty() && btnContentBrush) {
            const float lblLeft = iconBox.right + gapIconLabel;
            const D2D1_RECT_F lblRect = D2D1::RectF(
                lblLeft, bRect.top, lblLeft + lblMeasuredW, bRect.bottom);
            m_controlRenderTarget->DrawTextW(
                btnLabel.c_str(), static_cast<UINT32>(btnLabel.size()),
                m_btnLabelFormat.Get(), lblRect, btnContentBrush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP);
            keyLeft = lblRect.right + gapLabelKey;
        }

        if (!btnKeycap.empty() && keyPillW > 0.0f) {
            const D2D1_RECT_F keyRect = D2D1::RectF(
                keyLeft, midY - keyPillH * 0.5f, keyLeft + keyPillW, midY + keyPillH * 0.5f);
            const D2D1_ROUNDED_RECT keyPill = D2D1::RoundedRect(keyRect, 5.0f * s, 5.0f * s);
            if (m_ctrlKeycapBg) {
                m_ctrlKeycapBg->SetColor(isDark ? D2D1::ColorF(0x373B46) : D2D1::ColorF(0xFFFFFF));
            }
            ID2D1Brush* pillBg = m_ctrlKeycapBg.Get();
            ID2D1Brush* pillFg = m_ctrlTextPrimary.Get();
            if (pillBg) m_controlRenderTarget->FillRoundedRectangle(&keyPill, pillBg);
            if (pillFg) {
                m_controlRenderTarget->DrawTextW(
                    btnKeycap.c_str(), static_cast<UINT32>(btnKeycap.size()),
                    m_keycapFormat.Get(), keyRect, pillFg,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
    }

    const HRESULT endHr = m_controlRenderTarget->EndDraw();
    if (endHr == D2DERR_RECREATE_TARGET ||
        endHr == DXGI_ERROR_DEVICE_REMOVED ||
        endHr == DXGI_ERROR_DEVICE_RESET) {
        handleControlTargetDeviceLost();
    } else if (SUCCEEDED(endHr)) {
        m_controlBarDirty = false;
        m_lastRenderedState = state;
        m_lastRenderedWorkWidth = workWidth;
        m_lastRenderedPulseStep = pulseStep;
        m_lastRenderedHoveredBtn = m_hoveredBtn;
        m_lastRenderedPressedBtn = m_pressedBtn;
        m_lastRenderedStatus = statusText;
        m_lastRenderedMetrics = metricsStr;
    }
}

ScrollCaptureOverlay::ControlButtonId ScrollCaptureOverlay::hitTestControlButton(POINT clientPt, float padPx) const {
    const float x = static_cast<float>(clientPt.x);
    const float y = static_cast<float>(clientPt.y);
    for (const auto& item : m_buttonRects) {
        if (item.id != ControlButtonId::None &&
            x >= item.rect.left - padPx && x <= item.rect.right + padPx &&
            y >= item.rect.top - padPx && y <= item.rect.bottom + padPx) {
            return item.id;
        }
    }
    return ControlButtonId::None;
}

void ScrollCaptureOverlay::executeControlAction(ControlButtonId id) {
    if (m_finishRequested && id != ControlButtonId::None) {
        return;
    }
    switch (id) {
        case ControlButtonId::Shortcuts: {
            RECT anchor{};
            GetWindowRect(m_controlHwnd,&anchor);
            if (ScrollCapture::instance().isAutoScrolling()) ScrollCapture::instance().pause();
            unregisterTransientHotkeys();
            auto restore = [this] {
                if (!ScrollCapture::instance().isRunning()) return;
                m_layoutCacheValid=false;
                registerTransientHotkeys();
                syncPauseHotkeyWithRuntimeState();
                renderControlBar();
            };
            bindings::open(m_controlHwnd,bindings::Scope::Scroll,anchor,restore);
            if (!bindings::editing()) restore();
            break;
        }
        case ControlButtonId::TogglePause:
            ScrollCapture::instance().togglePause();
            syncPauseHotkeyWithRuntimeState();
            renderControlBar(true);
            m_dockDirty = true;
            renderDock(true);
            break;
        case ControlButtonId::Pin:
            m_finishRequested = true;
            renderControlBar(true);
            ScrollCapture::instance().requestFinish(ScrollFinishAction::Pin);
            break;
        case ControlButtonId::SaveAs:
            m_finishRequested = true;
            renderControlBar(true);
            ScrollCapture::instance().requestFinish(ScrollFinishAction::SaveAs);
            break;
        case ControlButtonId::Cancel:
            m_finishRequested = true;
            renderControlBar(true);
            ScrollCapture::instance().requestCancel();
            break;
        case ControlButtonId::Confirm:
            m_finishRequested = true;
            renderControlBar(true);
            ScrollCapture::instance().requestFinish(ScrollFinishAction::Confirm);
            break;
        default:
            break;
    }
}

LRESULT CALLBACK ScrollCaptureOverlay::wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto& self = instance();
    if (msg == WM_TIMER && wParam == 1) {
        self.render();
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

LRESULT CALLBACK ScrollCaptureOverlay::controlWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto& self = instance();
    switch (msg) {
        case WM_ERASEBKGND:
            return 1;

        case WM_PAINT: {
            PAINTSTRUCT ps{};
            BeginPaint(hwnd, &ps);
            EndPaint(hwnd, &ps);
            self.renderControlBar(true);
            return 0;
        }

        case WM_MOUSEACTIVATE:
            // 核心铁律：点击悬浮控制台绝不抢夺底层目标滚动窗口的焦点
            return MA_NOACTIVATE;

        case WM_SETCURSOR: {
            POINT pt{};
            if (GetCursorPos(&pt) && ScreenToClient(hwnd, &pt)) {
                const auto hit = self.hitTestControlButton(pt);
                SetCursor(LoadCursorW(nullptr, hit != ControlButtonId::None ? IDC_HAND : IDC_ARROW));
                return TRUE;
            }
            break;
        }

        case WM_MOUSEMOVE: {
            if (!self.m_trackingMouseLeave) {
                TRACKMOUSEEVENT tme{sizeof(TRACKMOUSEEVENT), TME_LEAVE, hwnd, 0};
                if (TrackMouseEvent(&tme)) {
                    self.m_trackingMouseLeave = true;
                }
            }
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const float tol = (self.m_pressedBtn != ControlButtonId::None) ? (4.0f * self.m_dpiScale) : 0.0f;
            const auto hit = self.hitTestControlButton(pt, tol);
            if (hit != self.m_hoveredBtn) {
                self.m_hoveredBtn = hit;
                self.renderControlBar();
            }
            return 0;
        }

        case WM_MOUSELEAVE: {
            self.m_trackingMouseLeave = false;
            if (self.m_pressedBtn == ControlButtonId::None && self.m_hoveredBtn != ControlButtonId::None) {
                self.m_hoveredBtn = ControlButtonId::None;
                self.renderControlBar();
            }
            return 0;
        }

        case WM_CAPTURECHANGED: {
            if (self.m_pressedBtn != ControlButtonId::None) {
                self.m_pressedBtn = ControlButtonId::None;
                self.renderControlBar();
            }
            return 0;
        }

        case WM_LBUTTONDOWN: {
            if (self.m_finishRequested) {
                return 0;
            }
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            const auto hit = self.hitTestControlButton(pt);
            self.m_pressedBtn = hit;
            self.m_hoveredBtn = hit;
            if (hit != ControlButtonId::None) {
                SetCapture(hwnd);
            }
            self.renderControlBar();
            return 0;
        }

        case WM_LBUTTONUP: {
            const POINT pt{GET_X_LPARAM(lParam), GET_Y_LPARAM(lParam)};
            // 先快照 pressed 再 ReleaseCapture()，避免 ReleaseCapture() 同步触发 WM_CAPTURECHANGED 清空 pressed
            const auto pressed = self.m_pressedBtn;
            self.m_pressedBtn = ControlButtonId::None;
            if (GetCapture() == hwnd) {
                ReleaseCapture();
            }
            auto releasedOn = self.hitTestControlButton(pt, 0.0f);
            if (releasedOn != pressed && pressed != ControlButtonId::None) {
                const float releaseTol = 4.0f * self.m_dpiScale;
                if (self.hitTestControlButton(pt, releaseTol) == pressed) {
                    releasedOn = pressed;
                }
            }
            self.m_hoveredBtn = self.hitTestControlButton(pt, 0.0f);
            self.renderControlBar();
            if (pressed != ControlButtonId::None && pressed == releasedOn) {
                self.executeControlAction(releasedOn);
            }
            return 0;
        }
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

LRESULT CALLBACK ScrollCaptureOverlay::dockWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    return tools3000::core::invokeWndProcNoThrow("ScrollCaptureOverlay::dockWndProc", hwnd, msg, wParam, lParam, [&]() -> LRESULT {
        auto& self = instance();
        switch (msg) {
            case WM_ERASEBKGND:
                return 1;

            case WM_PAINT: {
                PAINTSTRUCT ps{};
                BeginPaint(hwnd, &ps);
                EndPaint(hwnd, &ps);
                self.renderDock(true);
                return 0;
            }

            case WM_MOUSEACTIVATE:
                return MA_NOACTIVATE;

            case WM_TIMER: {
                if (wParam == kTimerIdDockAutoScroll) {
                    self.handleDockAutoScrollTick();
                    return 0;
                }
                break;
            }

            case WM_SETCURSOR: {
                POINT pt{};
                if (GetCursorPos(&pt) && ScreenToClient(hwnd, &pt)) {
                    const auto hit = (self.m_dockDraggingHandle == 1)
                        ? ScrollDockHitTarget::CropTopHandle
                        : ((self.m_dockDraggingHandle == 2)
                            ? ScrollDockHitTarget::CropBottomHandle
                            : hitTestScrollDock(self.m_lastDockLayout, static_cast<float>(pt.x),
                                                static_cast<float>(pt.y), true, self.m_dpiScale));
                    LPCWSTR curId = IDC_ARROW;
                    if (hit == ScrollDockHitTarget::CropTopHandle || hit == ScrollDockHitTarget::CropBottomHandle) {
                        curId = IDC_SIZENS;
                    } else if (self.m_dockDraggingScroll ||
                               (hit == ScrollDockHitTarget::Viewport && self.m_lastDockLayout.maxScrollPx > 1.0f)) {
                        curId = IDC_SIZEALL;
                    } else if (hit == ScrollDockHitTarget::ResetCrop ||
                               hit == ScrollDockHitTarget::CycleSpeed ||
                               hit == ScrollDockHitTarget::UndoSegment ||
                               hit == ScrollDockHitTarget::JumpToTopCrop ||
                               hit == ScrollDockHitTarget::JumpToBottomCrop ||
                               hit == ScrollDockHitTarget::ActionCopy ||
                               hit == ScrollDockHitTarget::ActionPin ||
                               hit == ScrollDockHitTarget::ActionSave ||
                               hit == ScrollDockHitTarget::ActionAnnotate) {
                        curId = IDC_HAND;
                    }
                    SetCursor(LoadCursorW(nullptr, curId));
                    return TRUE;
                }
                break;
            }

            case WM_MOUSEWHEEL: {
                const short delta = GET_WHEEL_DELTA_WPARAM(wParam);
                if (self.m_lastDockLayout.maxScrollPx > 1.0f) {
                    const float step = (static_cast<float>(-delta) / 120.0f) * 56.0f * self.m_dpiScale;
                    self.m_dockScrollOffsetPx = std::clamp(
                        self.m_dockScrollOffsetPx + step, 0.0f, self.m_lastDockLayout.maxScrollPx);
                    self.m_dockAutoFollowBottom =
                        (self.m_dockScrollOffsetPx >= self.m_lastDockLayout.maxScrollPx - 4.0f * self.m_dpiScale);
                    self.m_dockDirty = true;
                    self.renderDock(true);
                }
                return 0;
            }

            case WM_MOUSEMOVE: {
                if (!self.m_dockTrackingMouseLeave) {
                    TRACKMOUSEEVENT tme{sizeof(TRACKMOUSEEVENT), TME_LEAVE, hwnd, 0};
                    if (TrackMouseEvent(&tme)) {
                        self.m_dockTrackingMouseLeave = true;
                    }
                }
                const float mx = static_cast<float>(GET_X_LPARAM(lParam));
                const float my = static_cast<float>(GET_Y_LPARAM(lParam));
                if (self.m_dockDraggingHandle != 0 && self.m_dockFullImgH > 0) {
                    self.m_dockLastDragClientY = my;
                    const float autoStep = computeDockAutoScrollStepPx(
                        my, self.m_lastDockLayout.viewportRect, self.m_dpiScale);
                    const bool canAutoScroll =
                        (autoStep < -0.01f && self.m_dockScrollOffsetPx > 0.0f) ||
                        (autoStep > 0.01f && self.m_dockScrollOffsetPx < self.m_lastDockLayout.maxScrollPx);
                    if (canAutoScroll) {
                        self.startDockAutoScrollTimer();
                    } else {
                        self.stopDockAutoScrollTimer();
                    }
                    self.applyDockCropDragAtY(my);
                    return 0;
                }
                if (self.m_dockDraggingScroll && self.m_lastDockLayout.maxScrollPx > 1.0f) {
                    const float deltaY = my - self.m_dockScrollDragStartY;
                    self.m_dockScrollOffsetPx = std::clamp(
                        self.m_dockScrollDragStartOffset - deltaY, 0.0f, self.m_lastDockLayout.maxScrollPx);
                    self.m_dockAutoFollowBottom =
                        (self.m_dockScrollOffsetPx >= self.m_lastDockLayout.maxScrollPx - 4.0f * self.m_dpiScale);
                    self.m_dockDirty = true;
                    self.renderDock(true);
                    return 0;
                }
                const auto hit = hitTestScrollDock(self.m_lastDockLayout, mx, my, true, self.m_dpiScale);
                if (hit != self.m_dockHovered) {
                    self.m_dockHovered = hit;
                    self.m_dockDirty = true;
                    self.renderDock(true);
                }
                return 0;
            }

            case WM_MOUSELEAVE: {
                self.m_dockTrackingMouseLeave = false;
                if (self.m_dockDraggingHandle == 0 && !self.m_dockDraggingScroll &&
                    self.m_dockPressed == ScrollDockHitTarget::None &&
                    self.m_dockHovered != ScrollDockHitTarget::None) {
                    self.m_dockHovered = ScrollDockHitTarget::None;
                    self.m_dockDirty = true;
                    self.renderDock(true);
                }
                return 0;
            }

            case WM_CAPTURECHANGED: {
                self.stopDockAutoScrollTimer();
                self.hideCutLoupe();
                if (self.m_dockDraggingHandle != 0 || self.m_dockDraggingScroll ||
                    self.m_dockPressed != ScrollDockHitTarget::None) {
                    self.m_dockDraggingHandle = 0;
                    self.m_dockDraggingScroll = false;
                    self.m_dockPressed = ScrollDockHitTarget::None;
                    self.m_dockDirty = true;
                    self.renderDock(true);
                }
                return 0;
            }

            case WM_LBUTTONDOWN: {
                if (self.m_finishRequested) return 0;
                const float mx = static_cast<float>(GET_X_LPARAM(lParam));
                const float my = static_cast<float>(GET_Y_LPARAM(lParam));
                const auto hit = hitTestScrollDock(self.m_lastDockLayout, mx, my, true, self.m_dpiScale);
                if (hit == ScrollDockHitTarget::CropTopHandle || hit == ScrollDockHitTarget::CropBottomHandle) {
                    // 拉动裁切柄瞬间自动暂停底层自动滚动，确保画面绝对稳定跟手
                    if (ScrollCapture::instance().isAutoScrolling()) {
                        ScrollCapture::instance().pause();
                        self.syncPauseHotkeyWithRuntimeState();
                        self.renderControlBar(true);
                    }
                    self.m_dockDraggingHandle = (hit == ScrollDockHitTarget::CropTopHandle) ? 1 : 2;
                    self.m_dockLastDragClientY = my;
                    self.m_dockAutoFollowBottom = false;
                    SetCapture(hwnd);
                    self.m_dockDirty = true;
                    self.renderDock(true);
                    self.updateAndRenderCutLoupe();
                    return 0;
                }
                if (hit == ScrollDockHitTarget::Viewport && self.m_lastDockLayout.maxScrollPx > 1.0f) {
                    // 手机级手抓拖拉卷轴：在视口正文区按住直接拖曳上下翻看长图
                    self.m_dockDraggingScroll = true;
                    self.m_dockScrollDragStartY = my;
                    self.m_dockScrollDragStartOffset = self.m_dockScrollOffsetPx;
                    self.m_dockAutoFollowBottom = false;
                    SetCapture(hwnd);
                    return 0;
                }
                self.m_dockPressed = hit;
                self.m_dockHovered = hit;
                if (hit == ScrollDockHitTarget::ResetCrop ||
                    hit == ScrollDockHitTarget::CycleSpeed ||
                    hit == ScrollDockHitTarget::UndoSegment ||
                    hit == ScrollDockHitTarget::JumpToTopCrop ||
                    hit == ScrollDockHitTarget::JumpToBottomCrop ||
                    hit == ScrollDockHitTarget::ActionCopy ||
                    hit == ScrollDockHitTarget::ActionPin ||
                    hit == ScrollDockHitTarget::ActionSave ||
                    hit == ScrollDockHitTarget::ActionAnnotate) {
                    SetCapture(hwnd);
                }
                self.m_dockDirty = true;
                self.renderDock(true);
                return 0;
            }

            case WM_LBUTTONUP: {
                const float mx = static_cast<float>(GET_X_LPARAM(lParam));
                const float my = static_cast<float>(GET_Y_LPARAM(lParam));
                const int wasDragging = self.m_dockDraggingHandle;
                const bool wasDraggingScroll = self.m_dockDraggingScroll;
                const auto pressed = self.m_dockPressed;
                self.stopDockAutoScrollTimer();
                self.hideCutLoupe();
                self.m_dockDraggingHandle = 0;
                self.m_dockDraggingScroll = false;
                self.m_dockPressed = ScrollDockHitTarget::None;
                if (GetCapture() == hwnd) {
                    ReleaseCapture();
                }
                if (wasDragging != 0 || wasDraggingScroll) {
                    self.m_dockDirty = true;
                    self.renderDock(true);
                    return 0;
                }
                const auto releasedOn = hitTestScrollDock(self.m_lastDockLayout, mx, my, true, self.m_dpiScale);
                self.m_dockHovered = releasedOn;
                self.m_dockDirty = true;
                self.renderDock(true);
                if (pressed != ScrollDockHitTarget::None && pressed == releasedOn) {
                    self.executeDockAction(releasedOn);
                }
                return 0;
            }
        }
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    });
}

} // namespace tools3000::capture
