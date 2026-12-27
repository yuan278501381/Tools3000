#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ClipboardPinDragSession.h — GitHub Issue #561-B 零手势冲突剪贴板「拖出贴图」
//                             同线程模态追踪会话、光标微晶提示胶囊与多屏精准落点定位器
//
// 核心工程设计 (Header-Only / 0 CMake 侵入 / 0 capture 横向耦合):
//   1. ClipboardPinDragPolicy：纯数学可离线测试策略（多屏/负坐标/混合 DPI 居中防越界钳制、
//      窗内外投放裁决、Esc/反键取消优先级、单张本地图片文件安全解析、拖贴关闭策略）；
//   2. PinDragCursorBadge：按会话即建即毁的轻量化半透明微晶提示胶囊
//      (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST)，
//      复用 SharedGpuContext 多线程共享 ID2D1Factory + DirectWrite + 既有 16 语种词条，0 Emoji；
//   3. ClipboardPinDragSession::runModalSession：运行于 Tools3000-ClipSlint 同线程，
//      MsgWaitForMultipleObjects(8ms) + PeekMessageW + GetAsyncKeyState 追踪主键/中键松手，
//      支持左手鼠标 (SM_SWAPBUTTON)、Esc/反键实时取消，0ms 阻塞 C++ 主线程；
//   4. PinWindowDropRelocator：主线程短生命周期 WinEventHook，零修改 src/capture/* 即实现
//      新创建 PinWindow 平滑居中定位于松手屏幕坐标并自动按目标显示器工作区防出界钳制。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_CLIPBOARDPINDRAGSESSION_H
#define TOOLS3000_UI_CLIPBOARDPINDRAGSESSION_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include "clipboard/ClipboardManager.h"
#include "core/events/EventBus.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/SharedGpuContext.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "ui/ClipboardHoverPreviewWindow.h"
#include "ui/ClipboardPopupPolicy.h"

#include <windows.h>
#include <d2d1.h>
#include <dwrite.h>
#include <wrl/client.h>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdint>
#include <cwctype>
#include <filesystem>
#include <optional>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::ui {

enum class PinDragTriggerKind : uint32_t {
    Unknown = 0,
    InlinePinButton = 1,   ///< 入口 1：悬浮操作条「贴图」图标拖动 >= 6px (主键)
    CardMiddleButton = 2,  ///< 入口 2：卡片中键拖动 >= 7px (VK_MBUTTON)
    CardAltLeft = 3,       ///< 入口 3：卡片 Alt+左键拖动 >= 7px (主键)
};

enum class PinDragStatus : int32_t {
    Committed = 0,                 ///< 窗外松手，执行落点贴图
    CancelledInsidePopup = 1,      ///< 窗内松手，安全取消
    CancelledByEscape = 2,         ///< 按下 Esc 取消
    CancelledByOppositeButton = 3, ///< 按下反键取消
    CancelledByEarlyRelease = 4,   ///< 启动前起拖键已松开
    CancelledByWindowLost = 5,     ///< 源剪贴板窗口被隐藏或销毁
};

struct PinDragOutcome {
    PinDragStatus status = PinDragStatus::CancelledByEarlyRelease;
    POINT dropPoint{0, 0};
    PinDragTriggerKind trigger = PinDragTriggerKind::Unknown;

    constexpr bool committed() const noexcept {
        return status == PinDragStatus::Committed;
    }
};

/// 剪贴板拖出贴图纯数学策略与状态机（0 HWND 依赖，100% 离线单元测试覆盖）
struct ClipboardPinDragPolicy {
    static constexpr uint32_t TRACKING_POLL_INTERVAL_MS = 8;
    static constexpr uint64_t RELOCATE_TIMEOUT_MS = 2500;
    static constexpr int CAPSULE_CURSOR_OFFSET_X_DIP = 16;
    static constexpr int CAPSULE_CURSOR_OFFSET_Y_DIP = 20;
    static constexpr int CAPSULE_SCREEN_MARGIN_DIP = 8;

    static constexpr PinDragTriggerKind parseTriggerKind(uint32_t raw) noexcept {
        switch (raw) {
            case 1: return PinDragTriggerKind::InlinePinButton;
            case 2: return PinDragTriggerKind::CardMiddleButton;
            case 3: return PinDragTriggerKind::CardAltLeft;
            default: return PinDragTriggerKind::Unknown;
        }
    }

    static constexpr bool usesMiddleButton(PinDragTriggerKind trigger) noexcept {
        return trigger == PinDragTriggerKind::CardMiddleButton;
    }

    /// 判定物理屏幕坐标是否位于剪贴板弹窗矩形外部（采用与 Win32 PtInRect 一致的半开区间）
    static constexpr bool isPointOutsidePopupRect(const POINT& pt, const RECT& popupRect) noexcept {
        if (popupRect.right <= popupRect.left || popupRect.bottom <= popupRect.top) {
            return true;
        }
        return pt.x < popupRect.left || pt.x >= popupRect.right ||
               pt.y < popupRect.top || pt.y >= popupRect.bottom;
    }

    /// 计算以松手坐标为中心的贴图窗口左上角，并严格按目标显示器工作区防出界钳制（完整支持负坐标副屏与超大贴图）
    static inline POINT computeCenteredClampedOrigin(
        const POINT& dropCenter,
        int winW,
        int winH,
        const RECT& workArea) noexcept {
        const int safeW = (std::max)(1, winW);
        const int safeH = (std::max)(1, winH);
        const int workW = (std::max)(1, static_cast<int>(workArea.right - workArea.left));
        const int workH = (std::max)(1, static_cast<int>(workArea.bottom - workArea.top));

        const int rawX = static_cast<int>(dropCenter.x) - safeW / 2;
        const int rawY = static_cast<int>(dropCenter.y) - safeH / 2;

        const int clampedX = (safeW >= workW)
            ? static_cast<int>(workArea.left)
            : std::clamp(rawX, static_cast<int>(workArea.left), static_cast<int>(workArea.right) - safeW);
        const int clampedY = (safeH >= workH)
            ? static_cast<int>(workArea.top)
            : std::clamp(rawY, static_cast<int>(workArea.top), static_cast<int>(workArea.bottom) - safeH);
        return POINT{clampedX, clampedY};
    }

    /// 计算跟随光标微晶提示胶囊的屏幕左上角（默认右下偏置，近边缘智能翻转至左上，绝不挡住光标尖端与出屏）
    static inline POINT computeCapsulePosition(
        const POINT& cursorPt,
        int capsuleW,
        int capsuleH,
        const RECT& workArea,
        float dpiScale) noexcept {
        const float s = (dpiScale > 0.25f) ? dpiScale : 1.0f;
        const int offX = static_cast<int>(std::lround(CAPSULE_CURSOR_OFFSET_X_DIP * s));
        const int offY = static_cast<int>(std::lround(CAPSULE_CURSOR_OFFSET_Y_DIP * s));
        const int margin = static_cast<int>(std::lround(CAPSULE_SCREEN_MARGIN_DIP * s));
        const int safeW = (std::max)(1, capsuleW);
        const int safeH = (std::max)(1, capsuleH);

        int x = static_cast<int>(cursorPt.x) + offX;
        int y = static_cast<int>(cursorPt.y) + offY;

        if (x + safeW > static_cast<int>(workArea.right) - margin) {
            x = static_cast<int>(cursorPt.x) - offX - safeW;
        }
        if (y + safeH > static_cast<int>(workArea.bottom) - margin) {
            y = static_cast<int>(cursorPt.y) - offY - safeH;
        }

        const int minX = static_cast<int>(workArea.left) + margin;
        const int maxX = (std::max)(minX, static_cast<int>(workArea.right) - margin - safeW);
        const int minY = static_cast<int>(workArea.top) + margin;
        const int maxY = (std::max)(minY, static_cast<int>(workArea.bottom) - margin - safeH);
        return POINT{std::clamp(x, minX, maxX), std::clamp(y, minY, maxY)};
    }

    /// 拖贴模态循环单帧状态机裁决：返回 std::nullopt 表示继续追踪，否则返回确定终态
    static constexpr std::optional<PinDragStatus> evaluateTrackingStep(
        bool escDown,
        bool activeButtonDown,
        bool oppositeButtonEdgeDown,
        bool popupStillValid,
        const POINT& cursorPt,
        const RECT& popupRect) noexcept {
        if (escDown) {
            return PinDragStatus::CancelledByEscape;
        }
        if (!popupStillValid) {
            return PinDragStatus::CancelledByWindowLost;
        }
        if (oppositeButtonEdgeDown) {
            return PinDragStatus::CancelledByOppositeButton;
        }
        if (!activeButtonDown) {
            return isPointOutsidePopupRect(cursorPt, popupRect)
                ? PinDragStatus::Committed
                : PinDragStatus::CancelledInsidePopup;
        }
        return std::nullopt;
    }

    /// 拖出贴图完成后的剪贴板关窗策略：同时尊重置顶、keepOpenAfterDrag 与 hideOnPin
    static constexpr bool shouldHideClipboardAfterPinDrag(
        bool hideOnPin,
        bool keepOpenAfterDrag,
        bool windowPinned) noexcept {
        if (windowPinned || keepOpenAfterDrag) {
            return false;
        }
        return ClipboardPopupPolicy::shouldHideClipboardAfterPin(
            hideOnPin, windowPinned, /*autoOcr=*/false, /*autoTranslate=*/false);
    }

    /// 判定单个路径字符串是否为受支持的本地图片文件路径（拦截多行、空串与 UNC 网络路径）
    static inline bool isSupportedLocalImageFileString(std::string_view rawPath, std::string* outTrimmed = nullptr) {
        auto trimWs = [](std::string_view sv) -> std::string_view {
            while (!sv.empty() && (sv.front() == ' ' || sv.front() == '\t' || sv.front() == '\r' || sv.front() == '\n')) {
                sv.remove_prefix(1);
            }
            while (!sv.empty() && (sv.back() == ' ' || sv.back() == '\t' || sv.back() == '\r' || sv.back() == '\n')) {
                sv.remove_suffix(1);
            }
            return sv;
        };

        std::string_view singleLine;
        size_t pos = 0;
        while (pos < rawPath.size()) {
            const size_t nl = rawPath.find('\n', pos);
            const std::string_view part = (nl == std::string_view::npos)
                ? rawPath.substr(pos)
                : rawPath.substr(pos, nl - pos);
            const std::string_view cleaned = trimWs(part);
            if (!cleaned.empty()) {
                if (!singleLine.empty()) {
                    return false;  // 多文件列表不作为单张本地图片贴图
                }
                singleLine = cleaned;
            }
            if (nl == std::string_view::npos) break;
            pos = nl + 1;
        }

        if (singleLine.size() >= 2 && singleLine.front() == '"' && singleLine.back() == '"') {
            singleLine = trimWs(singleLine.substr(1, singleLine.size() - 2));
        }
        if (singleLine.empty()) return false;

        // 严格屏蔽 UNC 网络共享路径，防止离线 SMB 同步阻塞
        if ((singleLine.size() >= 2 && singleLine[0] == '\\' && singleLine[1] == '\\') ||
            (singleLine.size() >= 2 && singleLine[0] == '/' && singleLine[1] == '/')) {
            std::string prefixLower;
            prefixLower.reserve((std::min<size_t>)(singleLine.size(), 8));
            for (size_t i = 0; i < (std::min<size_t>)(singleLine.size(), 8); ++i) {
                prefixLower.push_back(static_cast<char>(std::tolower(static_cast<unsigned char>(singleLine[i]))));
            }
            if (prefixLower.rfind("\\\\?\\", 0) != 0 || prefixLower.rfind("\\\\?\\unc\\", 0) == 0) {
                return false;
            }
        }

        const size_t dot = singleLine.rfind('.');
        const size_t sep = singleLine.find_last_of("\\/");
        if (dot == std::string_view::npos || (sep != std::string_view::npos && dot < sep) || dot + 1 >= singleLine.size()) {
            return false;
        }
        std::string ext;
        ext.reserve(singleLine.size() - dot);
        for (size_t i = dot; i < singleLine.size(); ++i) {
            ext.push_back(static_cast<char>(std::tolower(static_cast<unsigned char>(singleLine[i]))));
        }
        static constexpr std::array<std::string_view, 9> kImageExts = {
            ".png", ".jpg", ".jpeg", ".bmp", ".webp", ".gif", ".tif", ".tiff", ".ico"
        };
        const bool isImg = std::find(kImageExts.begin(), kImageExts.end(), std::string_view(ext)) != kImageExts.end();
        if (isImg && outTrimmed) {
            outTrimmed->assign(singleLine.begin(), singleLine.end());
        }
        return isImg;
    }

    /// 解析并校验磁盘确实存在的单张本地图片文件路径
    static inline std::filesystem::path resolveExistingSingleLocalImagePath(std::string_view rawFilesText) {
        std::string cleanedUtf8;
        if (!isSupportedLocalImageFileString(rawFilesText, &cleanedUtf8)) {
            return {};
        }
        std::filesystem::path p(tools3000::core::WinUtils::utf8ToWstring(cleanedUtf8));
        std::error_code ec;
        if (p.empty() || !std::filesystem::exists(p, ec) || std::filesystem::is_directory(p, ec)) {
            return {};
        }
        return p;
    }
};

/// 轻量化半透明跟随光标微晶提示胶囊（会话级创建/销毁，0 常驻内存、0 抢焦、0 Emoji）
class PinDragCursorBadge {
public:
    PinDragCursorBadge() = default;
    ~PinDragCursorBadge() { destroy(); }

    PinDragCursorBadge(const PinDragCursorBadge&) = delete;
    PinDragCursorBadge& operator=(const PinDragCursorBadge&) = delete;

    bool create(bool darkMode, const tools3000::core::AccentColorRGB& accent) {
        m_dark = darkMode;
        m_accent = accent;
        if (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(&m_d2dFactory)) || !m_d2dFactory) {
            return false;
        }
        if (FAILED(DWriteCreateFactory(
                DWRITE_FACTORY_TYPE_SHARED,
                __uuidof(IDWriteFactory),
                reinterpret_cast<IUnknown**>(m_dwriteFactory.ReleaseAndGetAddressOf()))) ||
            !m_dwriteFactory) {
            return false;
        }

        static constexpr const wchar_t* kBadgeClass = L"Tools3000_ClipPinDragBadge";
        HINSTANCE hInst = GetModuleHandleW(nullptr);
        WNDCLASSEXW existing{};
        existing.cbSize = sizeof(existing);
        if (!GetClassInfoExW(hInst, kBadgeClass, &existing)) {
            WNDCLASSEXW wc{};
            wc.cbSize = sizeof(wc);
            wc.lpfnWndProc = &PinDragCursorBadge::wndProc;
            wc.hInstance = hInst;
            wc.lpszClassName = kBadgeClass;
            RegisterClassExW(&wc);
        }

        m_hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            kBadgeClass,
            L"",
            WS_POPUP,
            -32000, -32000, 1, 1,
            nullptr, nullptr, hInst, nullptr);
        if (!m_hwnd) {
            return false;
        }
        SetPropW(m_hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
        return true;
    }

    void update(const POINT& cursorPt, bool outsidePopup) {
        if (!m_hwnd || !IsWindow(m_hwnd)) return;
        HMONITOR mon = MonitorFromPoint(cursorPt, MONITOR_DEFAULTTONEAREST);
        const RECT work = tools3000::core::dpi::workArea(mon);
        const float scale = std::clamp(tools3000::core::WinUtils::getUiScaleForMonitor(mon), 1.0f, 3.0f);
        const int dpiBucket = static_cast<int>(std::lround(scale * 96.0f));

        const bool needRedraw = !m_renderedOnce || (outsidePopup != m_lastOutside) || (dpiBucket != m_lastDpi);
        if (needRedraw) {
            if (!renderSurface(cursorPt, work, scale, outsidePopup)) {
                return;
            }
            m_renderedOnce = true;
            m_lastOutside = outsidePopup;
            m_lastDpi = dpiBucket;
            if (!m_shown) {
                ShowWindow(m_hwnd, SW_SHOWNOACTIVATE);
                m_shown = true;
            }
            return;
        }

        const POINT pos = ClipboardPinDragPolicy::computeCapsulePosition(
            cursorPt, m_widthPx, m_heightPx, work, scale);
        SetWindowPos(m_hwnd, HWND_TOPMOST, pos.x, pos.y, 0, 0,
                     SWP_NOSIZE | SWP_NOACTIVATE);
    }

    void destroy() noexcept {
        if (m_hwnd) {
            if (IsWindow(m_hwnd)) {
                DestroyWindow(m_hwnd);
            }
            m_hwnd = nullptr;
        }
        m_dwriteFactory.Reset();
        m_d2dFactory.Reset();
        m_renderedOnce = false;
        m_shown = false;
    }

private:
    static LRESULT CALLBACK wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
        if (msg == WM_MOUSEACTIVATE) return MA_NOACTIVATE;
        if (msg == WM_NCHITTEST) return HTTRANSPARENT;
        return DefWindowProcW(hwnd, msg, wParam, lParam);
    }

    bool renderSurface(const POINT& cursorPt, const RECT& work, float scale, bool outsidePopup) {
        // 复用既有 16 语种原生词典词条（0 新增词典键、0 Emoji）
        const std::wstring pinLabel = tools3000::core::trW(L"屏幕贴图", L"Pin to Screen");
        const std::wstring label = outsidePopup
            ? pinLabel
            : (pinLabel + L" · " + tools3000::core::trW(L"按 Esc 取消", L"Press Esc to cancel"));

        Microsoft::WRL::ComPtr<IDWriteTextFormat> fmt;
        const float fontSize = 12.5f * scale;
        if (FAILED(m_dwriteFactory->CreateTextFormat(
                L"Segoe UI", nullptr,
                DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
                fontSize, L"", &fmt)) || !fmt) {
            return false;
        }
        fmt->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        fmt->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        fmt->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);

        Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
        if (FAILED(m_dwriteFactory->CreateTextLayout(
                label.c_str(), static_cast<UINT32>(label.size()), fmt.Get(),
                420.0f * scale, 48.0f * scale, &layout)) || !layout) {
            return false;
        }
        DWRITE_TEXT_METRICS tm{};
        if (FAILED(layout->GetMetrics(&tm))) {
            return false;
        }

        const float padX = 11.0f * scale;
        const float iconSize = 12.0f * scale;
        const float iconGap = 7.0f * scale;
        const float shadowPad = 4.0f * scale;
        const float pillW = padX + iconSize + iconGap + std::ceil(tm.widthIncludingTrailingWhitespace) + padX;
        const float pillH = std::max(28.0f * scale, std::ceil(tm.height) + 12.0f * scale);

        const int w = (std::max)(40, static_cast<int>(std::ceil(pillW + shadowPad * 2.0f)));
        const int h = (std::max)(24, static_cast<int>(std::ceil(pillH + shadowPad * 2.0f)));
        m_widthPx = w;
        m_heightPx = h;

        HDC memDc = CreateCompatibleDC(nullptr);
        if (!memDc) return false;

        BITMAPINFO bmi{};
        bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        void* bits = nullptr;
        HBITMAP dib = CreateDIBSection(memDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
        if (!dib) {
            DeleteDC(memDc);
            return false;
        }
        HGDIOBJ oldObj = SelectObject(memDc, dib);

        bool committed = false;
        D2D1_RENDER_TARGET_PROPERTIES props = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            96.0f, 96.0f);
        Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> rt;
        if (SUCCEEDED(m_d2dFactory->CreateDCRenderTarget(&props, &rt)) && rt) {
            RECT bindRc{0, 0, w, h};
            if (SUCCEEDED(rt->BindDC(memDc, &bindRc))) {
                rt->BeginDraw();
                rt->SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                rt->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                rt->Clear(D2D1::ColorF(0, 0, 0, 0));

                const float radius = pillH * 0.5f;
                const D2D1_ROUNDED_RECT shadowRr = D2D1::RoundedRect(
                    D2D1::RectF(shadowPad, shadowPad + 1.5f * scale, shadowPad + pillW, shadowPad + pillH + 1.5f * scale),
                    radius, radius);
                const D2D1_ROUNDED_RECT pillRr = D2D1::RoundedRect(
                    D2D1::RectF(shadowPad, shadowPad, shadowPad + pillW, shadowPad + pillH),
                    radius, radius);

                Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> shadowBrush;
                rt->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, m_dark ? 0.38f : 0.16f), &shadowBrush);
                if (shadowBrush) rt->FillRoundedRectangle(shadowRr, shadowBrush.Get());

                const D2D1_COLOR_F bgCol = outsidePopup
                    ? (m_dark ? D2D1::ColorF(0.09f, 0.11f, 0.16f, 0.94f) : D2D1::ColorF(0.99f, 0.99f, 1.0f, 0.96f))
                    : (m_dark ? D2D1::ColorF(0.12f, 0.13f, 0.16f, 0.88f) : D2D1::ColorF(0.96f, 0.97f, 0.98f, 0.92f));
                const D2D1_COLOR_F borderCol = outsidePopup
                    ? D2D1::ColorF(m_accent.r, m_accent.g, m_accent.b, 0.92f)
                    : (m_dark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.22f) : D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.18f));
                const D2D1_COLOR_F textCol = m_dark
                    ? D2D1::ColorF(0.95f, 0.96f, 0.98f, outsidePopup ? 1.0f : 0.85f)
                    : D2D1::ColorF(0.10f, 0.12f, 0.16f, outsidePopup ? 1.0f : 0.80f);
                const D2D1_COLOR_F iconCol = outsidePopup
                    ? D2D1::ColorF(m_accent.r, m_accent.g, m_accent.b, 1.0f)
                    : (m_dark ? D2D1::ColorF(0.72f, 0.76f, 0.84f, 0.90f) : D2D1::ColorF(0.38f, 0.42f, 0.50f, 0.90f));

                Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> bgBrush, borderBrush, textBrush, iconBrush;
                rt->CreateSolidColorBrush(bgCol, &bgBrush);
                rt->CreateSolidColorBrush(borderCol, &borderBrush);
                rt->CreateSolidColorBrush(textCol, &textBrush);
                rt->CreateSolidColorBrush(iconCol, &iconBrush);

                if (bgBrush) rt->FillRoundedRectangle(pillRr, bgBrush.Get());
                if (borderBrush) rt->DrawRoundedRectangle(pillRr, borderBrush.Get(), (outsidePopup ? 1.5f : 1.0f) * scale);

                // 纯矢量图钉/准星徽标（100% 矢量，0 Emoji）
                if (iconBrush) {
                    const float cx = shadowPad + padX + iconSize * 0.5f;
                    const float cy = shadowPad + pillH * 0.5f;
                    const float rOuter = iconSize * 0.44f;
                    const float rInner = iconSize * 0.18f;
                    if (outsidePopup) {
                        rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), rOuter, rOuter), iconBrush.Get(), 1.5f * scale);
                        rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), rInner, rInner), iconBrush.Get());
                    } else {
                        rt->DrawEllipse(D2D1::Ellipse(D2D1::Point2F(cx, cy), rOuter, rOuter), iconBrush.Get(), 1.3f * scale);
                        rt->DrawLine(D2D1::Point2F(cx - rInner, cy), D2D1::Point2F(cx + rInner, cy), iconBrush.Get(), 1.3f * scale);
                    }
                }

                if (textBrush) {
                    const float tx = shadowPad + padX + iconSize + iconGap;
                    const float ty = shadowPad + (pillH - tm.height) * 0.5f;
                    rt->DrawTextLayout(D2D1::Point2F(tx, ty), layout.Get(), textBrush.Get());
                }

                if (SUCCEEDED(rt->EndDraw())) {
                    const POINT pos = ClipboardPinDragPolicy::computeCapsulePosition(cursorPt, w, h, work, scale);
                    POINT srcPt{0, 0};
                    SIZE sz{w, h};
                    BLENDFUNCTION bf{};
                    bf.BlendOp = AC_SRC_OVER;
                    bf.SourceConstantAlpha = 255;
                    bf.AlphaFormat = AC_SRC_ALPHA;
                    POINT dstPt = pos;
                    committed = UpdateLayeredWindow(m_hwnd, nullptr, &dstPt, &sz, memDc, &srcPt, 0, &bf, ULW_ALPHA) != FALSE;
                }
            }
        }

        SelectObject(memDc, oldObj);
        DeleteObject(dib);
        DeleteDC(memDc);
        return committed;
    }

    HWND m_hwnd = nullptr;
    Microsoft::WRL::ComPtr<ID2D1Factory> m_d2dFactory;
    Microsoft::WRL::ComPtr<IDWriteFactory> m_dwriteFactory;
    tools3000::core::AccentColorRGB m_accent{0.231f, 0.510f, 0.965f};
    bool m_dark = false;
    bool m_renderedOnce = false;
    bool m_shown = false;
    bool m_lastOutside = false;
    int m_lastDpi = 96;
    int m_widthPx = 0;
    int m_heightPx = 0;
};

/// 主线程短生命周期新贴图精准落点定位器（零修改 src/capture/*，自动按目标显示器工作区居中钳制）
class PinWindowDropRelocator {
public:
    static constexpr const wchar_t* kPinWindowClass = L"Tools3000_PinWindow";

    static PinWindowDropRelocator& instance() {
        static PinWindowDropRelocator s;
        return s;
    }

    /// 枚举当前进程所有已存在的 PinWindow 句柄作为基线快照
    static std::unordered_set<HWND> captureExistingPinHwnds() {
        std::unordered_set<HWND> set;
        struct Ctx {
            DWORD pid;
            std::unordered_set<HWND>* out;
        } ctx{GetCurrentProcessId(), &set};
        EnumWindows([](HWND hwnd, LPARAM lp) -> BOOL {
            auto* c = reinterpret_cast<Ctx*>(lp);
            DWORD pid = 0;
            GetWindowThreadProcessId(hwnd, &pid);
            if (pid == c->pid && isPinWindowHwnd(hwnd)) {
                c->out->insert(hwnd);
            }
            return TRUE;
        }, reinterpret_cast<LPARAM>(&ctx));
        return set;
    }

    /// 必须在主线程调用：预约将下一张新建的 PinWindow 精准居中定位至 dropCenter（防越界）
    void armRelocateNextPin(const POINT& dropCenter, std::unordered_set<HWND> baselineHwnds) {
        const uint64_t now = GetTickCount64();
        pruneExpired(now);
        m_pending.push_back(PendingDrop{
            dropCenter,
            std::move(baselineHwnds),
            now + ClipboardPinDragPolicy::RELOCATE_TIMEOUT_MS
        });
        ensureHooksActive();
    }

    void shutdown() noexcept {
        m_pending.clear();
        m_claimedHwnds.clear();
        releaseHooks();
    }

private:
    struct PendingDrop {
        POINT dropCenter{0, 0};
        std::unordered_set<HWND> baseline;
        uint64_t deadlineTick = 0;
    };

    PinWindowDropRelocator() = default;

    static bool isPinWindowHwnd(HWND hwnd) noexcept {
        if (!hwnd || !IsWindow(hwnd)) return false;
        wchar_t cls[64]{};
        const int len = GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls)));
        return len > 0 && wcscmp(cls, kPinWindowClass) == 0;
    }

    void ensureHooksActive() {
        if (!m_winEventHook) {
            m_winEventHook = SetWinEventHook(
                EVENT_OBJECT_CREATE,
                EVENT_OBJECT_SHOW,
                nullptr,
                &PinWindowDropRelocator::winEventProc,
                GetCurrentProcessId(),
                GetCurrentThreadId(),
                WINEVENT_OUTOFCONTEXT);
        }
        if (m_cleanupTimerId == 0) {
            m_cleanupTimerId = SetTimer(nullptr, 0, 250, &PinWindowDropRelocator::cleanupTimerProc);
        }
    }

    void releaseHooks() noexcept {
        if (m_winEventHook) {
            UnhookWinEvent(m_winEventHook);
            m_winEventHook = nullptr;
        }
        if (m_cleanupTimerId != 0) {
            KillTimer(nullptr, m_cleanupTimerId);
            m_cleanupTimerId = 0;
        }
    }

    void pruneExpired(uint64_t now) {
        m_pending.erase(
            std::remove_if(m_pending.begin(), m_pending.end(),
                           [now](const PendingDrop& p) { return now >= p.deadlineTick; }),
            m_pending.end());
        if (m_pending.empty()) {
            m_claimedHwnds.clear();
            releaseHooks();
        }
    }

    void onCandidateWindow(HWND hwnd) {
        if (m_pending.empty() || !isPinWindowHwnd(hwnd)) return;
        if (m_claimedHwnds.find(hwnd) != m_claimedHwnds.end()) return;

        RECT pinRc{};
        if (!GetWindowRect(hwnd, &pinRc)) return;
        const int pinW = static_cast<int>(pinRc.right - pinRc.left);
        const int pinH = static_cast<int>(pinRc.bottom - pinRc.top);
        if (pinW <= 0 || pinH <= 0) return;

        const uint64_t now = GetTickCount64();
        pruneExpired(now);
        for (auto it = m_pending.begin(); it != m_pending.end(); ++it) {
            if (it->baseline.find(hwnd) != it->baseline.end()) {
                continue;
            }
            const POINT dropPt = it->dropCenter;
            m_pending.erase(it);
            m_claimedHwnds.insert(hwnd);

            HMONITOR mon = MonitorFromPoint(dropPt, MONITOR_DEFAULTTONEAREST);
            const RECT work = tools3000::core::dpi::workArea(mon);
            const POINT origin = ClipboardPinDragPolicy::computeCenteredClampedOrigin(
                dropPt, pinW, pinH, work);
            SetWindowPos(hwnd, nullptr, origin.x, origin.y, 0, 0,
                         SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            LOG_INFO("ClipboardPinDragSession: relocated new pin {}x{} to ({},{}) for drop ({},{})",
                     pinW, pinH, origin.x, origin.y, dropPt.x, dropPt.y);

            if (m_pending.empty()) {
                m_claimedHwnds.clear();
                releaseHooks();
            }
            return;
        }
    }

    static void CALLBACK winEventProc(
        HWINEVENTHOOK,
        DWORD event,
        HWND hwnd,
        LONG idObject,
        LONG idChild,
        DWORD,
        DWORD) {
        if (idObject != OBJID_WINDOW || idChild != CHILDID_SELF || !hwnd) return;
        if (event != EVENT_OBJECT_CREATE && event != EVENT_OBJECT_SHOW) return;
        instance().onCandidateWindow(hwnd);
    }

    static void CALLBACK cleanupTimerProc(HWND, UINT, UINT_PTR, DWORD) {
        instance().pruneExpired(GetTickCount64());
    }

    HWINEVENTHOOK m_winEventHook = nullptr;
    UINT_PTR m_cleanupTimerId = 0;
    std::vector<PendingDrop> m_pending;
    std::unordered_set<HWND> m_claimedHwnds;
};

/// 同线程原生剪贴板「拖出贴图」模态追踪引擎
class ClipboardPinDragSession {
public:
    static inline bool isPhysicalButtonDown(int vk) noexcept {
        return (static_cast<uint16_t>(GetAsyncKeyState(vk)) & 0x8000u) != 0;
    }

    static inline int primaryButtonVk() noexcept {
        return (GetSystemMetrics(SM_SWAPBUTTON) != 0) ? VK_RBUTTON : VK_LBUTTON;
    }

    static inline int secondaryButtonVk() noexcept {
        return (GetSystemMetrics(SM_SWAPBUTTON) != 0) ? VK_LBUTTON : VK_RBUTTON;
    }

    static inline bool isActiveTriggerButtonDown(PinDragTriggerKind trigger) noexcept {
        return ClipboardPinDragPolicy::usesMiddleButton(trigger)
            ? isPhysicalButtonDown(VK_MBUTTON)
            : isPhysicalButtonDown(primaryButtonVk());
    }

    static inline bool isOppositeCancelButtonDown(PinDragTriggerKind trigger) noexcept {
        if (ClipboardPinDragPolicy::usesMiddleButton(trigger)) {
            return isPhysicalButtonDown(VK_LBUTTON) || isPhysicalButtonDown(VK_RBUTTON);
        }
        return isPhysicalButtonDown(secondaryButtonVk());
    }

    /// 在拥有源 HWND 的线程同步运行轻量级拖贴追踪循环，直到松手或 Esc/反键取消
    static PinDragOutcome runModalSession(HWND sourceHwnd, PinDragTriggerKind trigger) {
        PinDragOutcome out{};
        out.trigger = trigger;
        if (trigger == PinDragTriggerKind::Unknown || !sourceHwnd || !IsWindow(sourceHwnd)) {
            out.status = PinDragStatus::CancelledByWindowLost;
            return out;
        }
        GetCursorPos(&out.dropPoint);
        if (!isActiveTriggerButtonDown(trigger)) {
            out.status = PinDragStatus::CancelledByEarlyRelease;
            return out;
        }

        const bool dark = tools3000::core::NativeThemePalette::isEffectiveDarkMode();
        const auto accent = tools3000::core::NativeThemePalette::getEffectiveAccentColorRGB();

        PinDragCursorBadge badge;
        (void)badge.create(dark, accent);

        bool prevOppositeDown = isOppositeCancelButtonDown(trigger);
        POINT lastPt{INT_MIN, INT_MIN};
        bool lastOutside = false;
        bool initializedVisual = false;

        for (;;) {
            MSG msg{};
            while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
                if (msg.message == WM_QUIT) {
                    PostQuitMessage(static_cast<int>(msg.wParam));
                    out.status = PinDragStatus::CancelledByWindowLost;
                    return out;
                }
                // 吞掉本线程 Esc 按键，防止穿透给剪贴板主窗导致误关窗
                if (msg.message == WM_KEYDOWN && msg.wParam == VK_ESCAPE) {
                    out.status = PinDragStatus::CancelledByEscape;
                    return out;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            POINT curPt{};
            GetCursorPos(&curPt);
            out.dropPoint = curPt;

            const bool popupValid = IsWindow(sourceHwnd) != FALSE && IsWindowVisible(sourceHwnd) != FALSE;
            RECT popupRect{0, 0, 0, 0};
            if (popupValid) {
                (void)GetWindowRect(sourceHwnd, &popupRect);
            }

            const bool escDown = isPhysicalButtonDown(VK_ESCAPE);
            const bool activeDown = isActiveTriggerButtonDown(trigger);
            const bool curOppositeDown = isOppositeCancelButtonDown(trigger);
            const bool oppositeEdge = curOppositeDown && !prevOppositeDown;
            prevOppositeDown = curOppositeDown;

            if (const auto done = ClipboardPinDragPolicy::evaluateTrackingStep(
                    escDown, activeDown, oppositeEdge, popupValid, curPt, popupRect)) {
                out.status = *done;
                return out;
            }

            const bool outside = ClipboardPinDragPolicy::isPointOutsidePopupRect(curPt, popupRect);
            if (!initializedVisual || curPt.x != lastPt.x || curPt.y != lastPt.y || outside != lastOutside) {
                badge.update(curPt, outside);
                lastPt = curPt;
                lastOutside = outside;
                initializedVisual = true;
            }

            (void)MsgWaitForMultipleObjects(
                0, nullptr, FALSE, ClipboardPinDragPolicy::TRACKING_POLL_INTERVAL_MS, QS_ALLINPUT);
        }
    }

    /// 带完整 #567 悬停预览防滞留护栏的同线程模态拖贴封装（供宿主极简接线）
    static PinDragOutcome runGuardedModalSession(
        HWND sourceHwnd,
        PinDragTriggerKind trigger,
        std::atomic<bool>& inNativeDrag,
        std::atomic<uint64_t>& hoverPreviewGen,
        std::atomic<uint64_t>& lastNativeDragEndTick) {
        PinDragOutcome out{};
        out.trigger = trigger;
        if (trigger == PinDragTriggerKind::Unknown || inNativeDrag.exchange(true, std::memory_order_acq_rel)) {
            out.status = PinDragStatus::CancelledByEarlyRelease;
            return out;
        }
        hoverPreviewGen.fetch_add(1, std::memory_order_acq_rel);
        ClipboardHoverPreviewWindow::instance().setSuppressed(true);
        ClipboardHoverPreviewWindow::instance().cancelAndHideAsync();

        struct Guard {
            std::atomic<bool>& dragFlag;
            std::atomic<uint64_t>& hoverGen;
            std::atomic<uint64_t>& endTick;
            ~Guard() {
                endTick.store(GetTickCount64(), std::memory_order_release);
                hoverGen.fetch_add(1, std::memory_order_acq_rel);
                ClipboardHoverPreviewWindow::instance().cancelAndHideAsync();
                ClipboardHoverPreviewWindow::instance().setSuppressed(false);
                dragFlag.store(false, std::memory_order_release);
            }
        } guard{inNativeDrag, hoverPreviewGen, lastNativeDragEndTick};

        return runModalSession(sourceHwnd, trigger);
    }

    /// 统一发布剪贴板条目的贴图事件（同时支持图片 blob / 单张本地图片文件 / 文本 / 色卡），
    /// 确认条目合法后再调用 beforePublish（执行 hide 或 armPasteKeepOpenGrace），确保零误关与精准时序；
    /// 若提供 dropCenter 则自动预约新建 PinWindow 精准居中落位于 dropCenter。
    template <typename BeforePublishFn>
    static bool dispatchClipboardPinEvent(
        uint64_t itemId,
        bool autoOcr,
        bool autoTranslate,
        bool hideAfter,
        const RECT& avoidRect,
        const POINT* dropCenter,
        BeforePublishFn&& beforePublish) {
        if (itemId == 0) return false;
        auto& mgr = tools3000::clipboard::ClipboardManager::instance();
        const auto item = mgr.getItem(itemId);
        const std::string itemNote = item.is_object() ? item.value("note", std::string{}) : std::string{};
        const std::string itemHash = item.is_object() ? item.value("contentHash", std::string{}) : std::string{};
        const std::string kind = item.is_object() ? item.value("kind", std::string{}) : std::string{};
        const RECT effectiveAvoid = dropCenter ? RECT{0, 0, 0, 0} : avoidRect;

        auto armDropIfNeeded = [dropCenter]() {
            if (dropCenter) {
                auto baseline = PinWindowDropRelocator::captureExistingPinHwnds();
                PinWindowDropRelocator::instance().armRelocateNextPin(*dropCenter, std::move(baseline));
            }
        };

        std::error_code ec;
        std::filesystem::path imgPath = mgr.resolveImageBlobPath(itemId);
        if (imgPath.empty() || !std::filesystem::exists(imgPath, ec)) {
            if (kind == "files" && item.is_object()) {
                std::string rawFiles = item.value("text", std::string{});
                if (rawFiles.empty()) rawFiles = item.value("preview", std::string{});
                imgPath = ClipboardPinDragPolicy::resolveExistingSingleLocalImagePath(rawFiles);
            } else {
                imgPath.clear();
            }
        }

        if (!imgPath.empty() && std::filesystem::exists(imgPath, ec)) {
            beforePublish();
            armDropIfNeeded();
            tools3000::core::EventBus::instance().publish(tools3000::core::ActionPinImageFileEvent{
                tools3000::core::WinUtils::wstringToUtf8(imgPath.wstring()),
                autoOcr, autoTranslate, false, itemId, itemNote, itemHash, !hideAfter, effectiveAvoid
            });
            return true;
        }

        if (item.is_object() && (kind == "text" || kind == "color")) {
            std::string fullText = item.value("text", std::string{});
            if (fullText.empty() && kind == "color") fullText = item.value("colorHex", std::string{});
            if (fullText.empty()) fullText = item.value("preview", std::string{});
            if (!fullText.empty()) {
                beforePublish();
                armDropIfNeeded();
                tools3000::core::EventBus::instance().publish(tools3000::core::ActionPinTextEvent{
                    std::move(fullText), itemId, itemNote, itemHash, !hideAfter, effectiveAvoid
                });
                return true;
            }
        }
        return false;
    }
};

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_CLIPBOARDPINDRAGSESSION_H
