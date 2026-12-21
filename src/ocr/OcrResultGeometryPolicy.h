#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrResultGeometryPolicy.h — 翻译/OCR 结果窗口几何稳定与跨屏位置/尺寸记忆策略 (SSOT)
//
// 世界级 5 支柱契约（彻底根治结果窗偏屏、切 Tab 跳位、点文本飘右上角、每次打开回默认小窗）：
//   1. 切 Tab 原地锁定：窗内切换「原位 / 对照 / 文本」绝对不重算窗口坐标与缩小宽高；
//      仅在切入「对照」双栏且当前窗宽过窄 (< 680 DIP) 时就地温和微扩以防双栏挤压；
//   2. 跨屏 DIP 尺寸记忆：监听 WM_EXITSIZEMOVE，仅在用户真实调整宽高后按 DPI 归一化为
//      逻辑 DIP 持久化至 `/ocr/resultWindowWidthDip` & `/ocr/resultWindowHeightDip`，
//      受 `/ocr/rememberResultWindowSize`（默认 true）统一控制；
//   3. 跨屏相对比例位置记忆与默认居中：通过 `/ocr/resultWindowPlacementMode` 支持
//      Remember（默认，首次严格在当前活跃显示器正中打开，拖放后按工作区相对比例 [0,1] 持久化，
//      换屏/拔屏自动安全钳制不越界）、Center（始终严格居中）与 NearAnchor（紧贴选区/贴图）；
//   4. 统一就地展开：不再按视图模式分叉把「文本」踹飞到屏幕边缘；
//   5. 一键复位居中与自适应尺寸：双击标题栏空白处同时清空已记忆尺寸与位置，立即回到屏幕正中。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_OCR_OCRRESULTGEOMETRYPOLICY_H
#define TOOLS3000_OCR_OCRRESULTGEOMETRYPOLICY_H

#include <windows.h>

#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdlib>
#include <string>
#include <string_view>

namespace tools3000::ocr {

enum class OcrResultPlacementMode : uint8_t {
    Remember = 0,    // 默认：记住上次拖放位置（首次严格居中于当前活跃显示器工作区正中）
    Center = 1,      // 始终严格居中于当前活跃显示器工作区正中
    NearAnchor = 2,  // 跟随选区就近展开 / 贴图侧停靠
};

/// 用户拖放/调整窗口大小后的待落盘几何增量（零 JSON 耦合，便于单测与跨 TU 复用）
struct OcrGeometryDelta {
    bool hasSize = false;
    int widthDip = 0;
    int heightDip = 0;
    bool hasPosition = false;
    double posXRatio = 0.5;
    double posYRatio = 0.5;
    std::string monitorDevice;

    bool empty() const noexcept {
        return !hasSize && !hasPosition;
    }
};

struct OcrResultGeometryPolicy {
    static constexpr const char* kRememberSizeKey = "/ocr/rememberResultWindowSize";
    static constexpr const char* kSavedWidthDipKey = "/ocr/resultWindowWidthDip";
    static constexpr const char* kSavedHeightDipKey = "/ocr/resultWindowHeightDip";
    static constexpr const char* kPlacementModeKey = "/ocr/resultWindowPlacementMode";
    static constexpr const char* kSavedPosValidKey = "/ocr/resultWindowPosValid";
    static constexpr const char* kSavedPosXRatioKey = "/ocr/resultWindowPosXRatio";
    static constexpr const char* kSavedPosYRatioKey = "/ocr/resultWindowPosYRatio";
    static constexpr const char* kSavedMonitorKey = "/ocr/resultWindowMonitor";

    static constexpr int kMinSavedDipW = 420;
    static constexpr int kMinSavedDipH = 300;
    static constexpr int kMaxSavedDipW = 2800;
    static constexpr int kMaxSavedDipH = 2000;
    static constexpr int kSplitMinComfortableDipW = 680;
    static constexpr int kResizePersistDeltaPx = 4;
    static constexpr int kMovePersistDeltaPx = 4;

    static OcrResultPlacementMode parsePlacementMode(std::string_view raw) noexcept {
        if (raw == "center") return OcrResultPlacementMode::Center;
        if (raw == "near_anchor") return OcrResultPlacementMode::NearAnchor;
        return OcrResultPlacementMode::Remember;
    }

    static constexpr const char* placementModeToString(OcrResultPlacementMode mode) noexcept {
        switch (mode) {
            case OcrResultPlacementMode::Center: return "center";
            case OcrResultPlacementMode::NearAnchor: return "near_anchor";
            case OcrResultPlacementMode::Remember:
            default: return "remember";
        }
    }

    static constexpr bool hasValidSavedDipSize(int widthDip, int heightDip) noexcept {
        return widthDip >= kMinSavedDipW && heightDip >= kMinSavedDipH &&
               widthDip <= kMaxSavedDipW && heightDip <= kMaxSavedDipH;
    }

    static constexpr SIZE clampSavedDipSize(int widthDip, int heightDip) noexcept {
        return SIZE{
            std::clamp(widthDip, kMinSavedDipW, kMaxSavedDipW),
            std::clamp(heightDip, kMinSavedDipH, kMaxSavedDipH),
        };
    }

    /// 完整首次弹出窗口矩形解析（支持 Remember / Center / NearAnchor 三模式）：
    /// - Remember（默认）：已有合法保存位置时按目标显示器安全可移动区间 [minX,maxX]x[minY,maxY]
    ///   的 [0.0, 1.0] 相对比例精准还原（换小屏/拔屏永不越界）；首次尚未拖放时严格居中于工作区正中；
    /// - Center：忽略历史位置与锚点，永远严格居中于当前活跃显示器工作区正中；
    /// - NearAnchor：按锚点就近展开（无图 dockBesideAnchor=true 时优先吸附锚点右侧/左侧）。
    static RECT resolveInitialWindowRect(
        const RECT& workArea,
        float scale,
        int marginPx,
        bool hasAnchorRect,
        const RECT& anchorRect,
        bool rememberSize,
        int savedWidthDip,
        int savedHeightDip,
        SIZE adaptiveSizePx,
        bool dockBesideAnchor,
        OcrResultPlacementMode placementMode,
        bool savedPosValid = false,
        double savedPosXRatio = 0.5,
        double savedPosYRatio = 0.5) noexcept {
        const float safeScale = (scale > 0.25f) ? scale : 1.0f;
        const int safeMargin = (std::max)(0, marginPx);
        const int workW = (std::max)(1, static_cast<int>(workArea.right - workArea.left));
        const int workH = (std::max)(1, static_cast<int>(workArea.bottom - workArea.top));
        const int availW = (std::max)(1, workW - safeMargin * 2);
        const int availH = (std::max)(1, workH - safeMargin * 2);

        int w = static_cast<int>(adaptiveSizePx.cx);
        int h = static_cast<int>(adaptiveSizePx.cy);
        if (rememberSize && hasValidSavedDipSize(savedWidthDip, savedHeightDip)) {
            w = static_cast<int>(std::lround(static_cast<float>(savedWidthDip) * safeScale));
            h = static_cast<int>(std::lround(static_cast<float>(savedHeightDip) * safeScale));
        }

        const int minW = (std::min)(availW, static_cast<int>(std::lround(kMinSavedDipW * safeScale)));
        const int minH = (std::min)(availH, static_cast<int>(std::lround(kMinSavedDipH * safeScale)));
        w = std::clamp(w, (std::max)(1, minW), availW);
        h = std::clamp(h, (std::max)(1, minH), availH);

        const int minX = static_cast<int>(workArea.left) + safeMargin;
        const int maxX = (std::max)(minX, static_cast<int>(workArea.right) - safeMargin - w);
        const int minY = static_cast<int>(workArea.top) + safeMargin;
        const int maxY = (std::max)(minY, static_cast<int>(workArea.bottom) - safeMargin - h);

        int x = std::clamp(static_cast<int>(workArea.left) + (workW - w) / 2, minX, maxX);
        int y = std::clamp(static_cast<int>(workArea.top) + (workH - h) / 2, minY, maxY);

        if (placementMode == OcrResultPlacementMode::Remember) {
            if (savedPosValid && std::isfinite(savedPosXRatio) && std::isfinite(savedPosYRatio)) {
                const double rx = std::clamp(savedPosXRatio, 0.0, 1.0);
                const double ry = std::clamp(savedPosYRatio, 0.0, 1.0);
                const int spanX = (std::max)(0, maxX - minX);
                const int spanY = (std::max)(0, maxY - minY);
                x = std::clamp(
                    minX + static_cast<int>(std::lround(static_cast<double>(spanX) * rx)),
                    minX,
                    maxX);
                y = std::clamp(
                    minY + static_cast<int>(std::lround(static_cast<double>(spanY) * ry)),
                    minY,
                    maxY);
            }
            return RECT{x, y, x + w, y + h};
        }

        if (placementMode == OcrResultPlacementMode::Center) {
            return RECT{x, y, x + w, y + h};
        }

        // OcrResultPlacementMode::NearAnchor
        if (hasAnchorRect && anchorRect.right > anchorRect.left && anchorRect.bottom > anchorRect.top) {
            if (dockBesideAnchor) {
                const int gap = (std::max)(1, static_cast<int>(std::lround(14.0f * safeScale)));
                const int rightSpace = static_cast<int>(workArea.right) - safeMargin - static_cast<int>(anchorRect.right);
                const int leftSpace = static_cast<int>(anchorRect.left) - minX;
                if (rightSpace >= w + gap) {
                    x = static_cast<int>(anchorRect.right) + gap;
                    y = std::clamp(static_cast<int>(anchorRect.top), minY, maxY);
                } else if (leftSpace >= w + gap) {
                    x = static_cast<int>(anchorRect.left) - gap - w;
                    y = std::clamp(static_cast<int>(anchorRect.top), minY, maxY);
                } else {
                    x = maxX;
                    y = std::clamp(static_cast<int>(anchorRect.top) + gap, minY, maxY);
                }
            } else {
                const int anchorCx = static_cast<int>((static_cast<int64_t>(anchorRect.left) + anchorRect.right) / 2);
                const int anchorCy = static_cast<int>((static_cast<int64_t>(anchorRect.top) + anchorRect.bottom) / 2);
                x = std::clamp(anchorCx - w / 2, minX, maxX);
                y = std::clamp(anchorCy - h / 2, minY, maxY);
            }
        }

        return RECT{x, y, x + w, y + h};
    }

    /// 向后兼容旧签名入口（显式走 NearAnchor 语义以保持既有历史测试兼容）
    static RECT resolveInitialWindowRect(
        const RECT& workArea,
        float scale,
        int marginPx,
        bool hasAnchorRect,
        const RECT& anchorRect,
        bool rememberSize,
        int savedWidthDip,
        int savedHeightDip,
        SIZE adaptiveSizePx,
        bool dockBesideAnchor = false) noexcept {
        return resolveInitialWindowRect(
            workArea,
            scale,
            marginPx,
            hasAnchorRect,
            anchorRect,
            rememberSize,
            savedWidthDip,
            savedHeightDip,
            adaptiveSizePx,
            dockBesideAnchor,
            OcrResultPlacementMode::NearAnchor,
            false,
            0.5,
            0.5);
    }

    /// 窗内切换「原位 / 对照 / 文本」Tab：严格原地锁位，绝不跳动/缩窗/飘向右上角；
    /// 仅当切入「对照」双栏且当前窗宽窄于 680 DIP 时就地温和微扩防止左右栏挤压。
    static RECT resolveTabSwitchRect(
        const RECT& currentWindowRect,
        const RECT& workArea,
        float scale,
        int marginPx,
        bool isSplitTarget) noexcept {
        RECT out = currentWindowRect;
        const int curW = static_cast<int>(currentWindowRect.right - currentWindowRect.left);
        const int curH = static_cast<int>(currentWindowRect.bottom - currentWindowRect.top);
        if (curW <= 0 || curH <= 0) {
            return out;
        }
        if (!isSplitTarget) {
            return out;
        }

        const float safeScale = (scale > 0.25f) ? scale : 1.0f;
        const int safeMargin = (std::max)(0, marginPx);
        const int availW = (std::max)(
            1, static_cast<int>(workArea.right - workArea.left) - safeMargin * 2);
        const int minSplitW = (std::min)(
            availW, static_cast<int>(std::lround(kSplitMinComfortableDipW * safeScale)));
        if (curW >= minSplitW) {
            return out;
        }

        const int newW = minSplitW;
        int newX = static_cast<int>(currentWindowRect.left);
        const int minX = static_cast<int>(workArea.left) + safeMargin;
        const int maxX = (std::max)(minX, static_cast<int>(workArea.right) - safeMargin - newW);
        if (newX > maxX) {
            newX = maxX;
        } else if (newX < minX) {
            newX = minX;
        }
        out.left = newX;
        out.right = newX + newW;
        // top 与 height 100% 保持原地不变
        return out;
    }

    /// 仅当用户在 WM_EXITSIZEMOVE 中真实调整了尺寸（而非纯移动窗口位置）时返回归一化 DIP
    static bool computeUserResizedDipSize(
        int prevW,
        int prevH,
        int curW,
        int curH,
        float scale,
        int& outWidthDip,
        int& outHeightDip) noexcept {
        if (curW <= 0 || curH <= 0 || scale <= 0.25f) {
            return false;
        }
        if (std::abs(curW - prevW) < kResizePersistDeltaPx &&
            std::abs(curH - prevH) < kResizePersistDeltaPx) {
            return false;
        }
        const SIZE clamped = clampSavedDipSize(
            static_cast<int>(std::lround(static_cast<float>(curW) / scale)),
            static_cast<int>(std::lround(static_cast<float>(curH) / scale)));
        outWidthDip = static_cast<int>(clamped.cx);
        outHeightDip = static_cast<int>(clamped.cy);
        return true;
    }

    /// 仅当用户在 WM_EXITSIZEMOVE / 拖动中真实移动了窗口位置（变化 >= 4px）时，
    /// 归一化计算当前工作区安全可移动区间 [minX, maxX] x [minY, maxY] 内的 [0.0, 1.0] 相对比例。
    static bool computeUserMovedPositionRatio(
        int prevX,
        int prevY,
        const RECT& curWindowRect,
        const RECT& workArea,
        int marginPx,
        double& outXRatio,
        double& outYRatio) noexcept {
        const int curW = static_cast<int>(curWindowRect.right - curWindowRect.left);
        const int curH = static_cast<int>(curWindowRect.bottom - curWindowRect.top);
        if (curW <= 0 || curH <= 0) {
            return false;
        }
        if (std::abs(static_cast<int>(curWindowRect.left) - prevX) < kMovePersistDeltaPx &&
            std::abs(static_cast<int>(curWindowRect.top) - prevY) < kMovePersistDeltaPx) {
            return false;
        }
        const int safeMargin = (std::max)(0, marginPx);
        const int minX = static_cast<int>(workArea.left) + safeMargin;
        const int maxX = (std::max)(minX, static_cast<int>(workArea.right) - safeMargin - curW);
        const int minY = static_cast<int>(workArea.top) + safeMargin;
        const int maxY = (std::max)(minY, static_cast<int>(workArea.bottom) - safeMargin - curH);
        const int spanX = maxX - minX;
        const int spanY = maxY - minY;
        outXRatio = (spanX > 0)
            ? std::clamp(
                  static_cast<double>(static_cast<int>(curWindowRect.left) - minX) /
                      static_cast<double>(spanX),
                  0.0,
                  1.0)
            : 0.5;
        outYRatio = (spanY > 0)
            ? std::clamp(
                  static_cast<double>(static_cast<int>(curWindowRect.top) - minY) /
                      static_cast<double>(spanY),
                  0.0,
                  1.0)
            : 0.5;
        return true;
    }

    static int scaleDipMetric(int logicalPixels, float scale) noexcept {
        return (std::max)(
            1, static_cast<int>(std::lround(logicalPixels * std::clamp(scale, 1.0f, 5.0f))));
    }

    /// 查询显示器 Win32 设备名（UTF-8，如 `\\.\DISPLAY1`）用于跨屏位置记忆匹配
    static std::string queryMonitorDeviceNameUtf8(HMONITOR monitor) {
        if (!monitor) return {};
        MONITORINFOEXW info{};
        info.cbSize = sizeof(info);
        if (!GetMonitorInfoW(monitor, &info)) return {};
        const int wideLen = static_cast<int>(wcsnlen(info.szDevice, CCHDEVICENAME));
        if (wideLen <= 0) return {};
        const int utf8Len = WideCharToMultiByte(
            CP_UTF8, 0, info.szDevice, wideLen, nullptr, 0, nullptr, nullptr);
        if (utf8Len <= 0) return {};
        std::string out(static_cast<size_t>(utf8Len), '\0');
        WideCharToMultiByte(
            CP_UTF8, 0, info.szDevice, wideLen, out.data(), utf8Len, nullptr, nullptr);
        return out;
    }

    /// 按 UTF-8 显示器设备名枚举并匹配活跃显示器句柄（拔屏/改名安全返回 nullptr）
    static HMONITOR findMonitorByDeviceName(const std::string& targetDevice) {
        if (targetDevice.empty()) return nullptr;
        struct MonitorLookupCtx {
            const std::string* target = nullptr;
            HMONITOR found = nullptr;
        } ctx{&targetDevice, nullptr};
        EnumDisplayMonitors(
            nullptr,
            nullptr,
            [](HMONITOR hMon, HDC, LPRECT, LPARAM lParam) -> BOOL {
                auto* c = reinterpret_cast<MonitorLookupCtx*>(lParam);
                if (!c || !c->target) return FALSE;
                if (queryMonitorDeviceNameUtf8(hMon) == *c->target) {
                    c->found = hMon;
                    return FALSE;
                }
                return TRUE;
            },
            reinterpret_cast<LPARAM>(&ctx));
        return ctx.found;
    }

    /// 按定位模式优先级解析目标显示器：记忆显示器 -> 锚点矩形所在屏 -> 活跃回退屏
    static HMONITOR resolveTargetMonitor(
        OcrResultPlacementMode placementMode,
        bool savedPosValid,
        const std::string& savedMonitor,
        bool hasAnchorRect,
        const RECT& anchorRect,
        HMONITOR fallbackMonitor) {
        HMONITOR monitor = nullptr;
        if (placementMode == OcrResultPlacementMode::Remember && savedPosValid && !savedMonitor.empty()) {
            monitor = findMonitorByDeviceName(savedMonitor);
        }
        if (!monitor && hasAnchorRect && anchorRect.right > anchorRect.left &&
            anchorRect.bottom > anchorRect.top) {
            monitor = MonitorFromRect(&anchorRect, MONITOR_DEFAULTTONEAREST);
        }
        return monitor ? monitor : fallbackMonitor;
    }

    /// 按工作台视图模式与源图尺寸计算首次弹出时的自适应逻辑物理尺寸
    static SIZE computeAdaptiveWindowSize(
        bool hasWorkbenchImage,
        bool isInPlaceMode,
        bool isSplitMode,
        int imageCols,
        int imageRows,
        float scale,
        float basePadding,
        float baseHeaderHeight,
        float baseFooterHeight,
        int availableWidth,
        int availableHeight,
        SIZE baseWindowSize) noexcept {
        SIZE adaptive = baseWindowSize;
        if (hasWorkbenchImage && isInPlaceMode) {
            const float padX = (basePadding * 2.0f + 20.0f) * scale;
            const float padY = (baseHeaderHeight + baseFooterHeight + 20.0f) * scale;
            const int minW = scaleDipMetric(580, scale);
            const int minH = scaleDipMetric(400, scale);
            const int maxW = (std::min)(availableWidth, scaleDipMetric(1080, scale));
            const int maxH = (std::min)(availableHeight, scaleDipMetric(760, scale));
            const int desiredW = static_cast<int>(std::ceil(static_cast<float>(imageCols) + padX));
            const int desiredH = static_cast<int>(std::ceil(static_cast<float>(imageRows) + padY));
            adaptive.cx = std::clamp(desiredW, (std::min)(minW, maxW), (std::max)(1, maxW));
            adaptive.cy = std::clamp(desiredH, (std::min)(minH, maxH), (std::max)(1, maxH));
        } else if (hasWorkbenchImage && isSplitMode) {
            adaptive.cx = (std::min)(availableWidth, scaleDipMetric(920, scale));
            adaptive.cy = (std::min)(availableHeight, scaleDipMetric(580, scale));
        } else {
            adaptive.cx = (std::min)(adaptive.cx, static_cast<LONG>(availableWidth));
            adaptive.cy = (std::min)(adaptive.cy, static_cast<LONG>(availableHeight));
        }
        return adaptive;
    }

    /// 计算用户调整尺寸或拖拽移动后的几何增量载体（供持久化层按需合并写入配置）
    static OcrGeometryDelta computeGeometryDelta(
        bool rememberSize,
        OcrResultPlacementMode placementMode,
        int startX,
        int startY,
        int startW,
        int startH,
        const RECT& curWindowRect,
        const RECT& workArea,
        float scale,
        int marginPx,
        HMONITOR monitor) {
        OcrGeometryDelta delta{};
        const int curW = static_cast<int>(curWindowRect.right - curWindowRect.left);
        const int curH = static_cast<int>(curWindowRect.bottom - curWindowRect.top);
        if (curW <= 0 || curH <= 0) {
            return delta;
        }
        if (rememberSize &&
            computeUserResizedDipSize(startW, startH, curW, curH, scale, delta.widthDip, delta.heightDip)) {
            delta.hasSize = true;
        }
        if (placementMode == OcrResultPlacementMode::Remember &&
            computeUserMovedPositionRatio(
                startX, startY, curWindowRect, workArea, marginPx, delta.posXRatio, delta.posYRatio)) {
            delta.hasPosition = true;
            delta.monitorDevice = queryMonitorDeviceNameUtf8(monitor);
        }
        return delta;
    }

    /// 窗内切换「原位 / 对照 / 文本」Tab 时原地校验并按需微扩窗口矩形（无变化则零 SetWindowPos）
    static void applyTabSwitchWindowRectIfNeeded(
        HWND hwnd,
        const RECT& workArea,
        float scale,
        int marginPx,
        bool isSplitTarget) noexcept {
        RECT curRc{};
        if (!hwnd || !GetWindowRect(hwnd, &curRc)) return;
        const RECT nextRc = resolveTabSwitchRect(curRc, workArea, scale, marginPx, isSplitTarget);
        if (nextRc.left != curRc.left || nextRc.top != curRc.top ||
            nextRc.right != curRc.right || nextRc.bottom != curRc.bottom) {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                nextRc.left,
                nextRc.top,
                nextRc.right - nextRc.left,
                nextRc.bottom - nextRc.top,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        }
    }
};

}  // namespace tools3000::ocr

#endif  // TOOLS3000_OCR_OCRRESULTGEOMETRYPOLICY_H
