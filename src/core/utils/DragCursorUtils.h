#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// DragCursorUtils — 高分屏自适应现代抓取手形光标 (grab / grabbing) 共享工厂
//
// 职责:
//   1. Windows 系统内置光标 (IDC_*) 缺失现代桌面标准的开手(grab)/握拳(grabbing) 光标，
//      本模块基于 Direct2D 抗锯齿矢量路径 + 32-bit Straight-BGRA Alpha 转换按物理 DPI
//      动态生成并缓存与 Slint / Chromium 视觉完全一致的抓取手形光标；
//   2. 零外部 .cur 文件依赖、零安装体积膨胀、100% 支持 100%~250%+ 混合多屏 DPI；
//   3. 供主菜单(SettingsWindow)、文件搜索(SearchWindow)、历史剪贴板(ClipboardWindow)、
//      划词翻译(QuickTranslatePopupWindow)、粘贴队列(PasteQueueOverlay) 统一复用。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_DRAGCURSORUTILS_H
#define TOOLS3000_CORE_UTILS_DRAGCURSORUTILS_H

#include "core/utils/Export.h"

#include <windows.h>

namespace tools3000::core {

class TOOLS3000CORE_API DragCursorUtils final {
public:
    /// 纯算法：根据物理 DPI 缩放倍率计算光标像素尺寸（偶数对齐，夹紧在 [24, 64]）
    static int resolveCursorPixelSize(float dpiScale) noexcept;

    /// 获取与 Slint / Chromium 同风格的高分屏抓取手形光标 (grabbing=false 为张开手，true 为握紧手)
    /// 返回的 HCURSOR 由内部按 (grabbing, dpiBucket) 缓存托管，调用方严禁 DestroyCursor。
    static HCURSOR getGrabCursor(bool grabbing, float dpiScale) noexcept;

    /// 便捷重载：自动读取指定窗口所在显示器的有效 DPI 缩放并返回对应抓取手形光标
    static HCURSOR getGrabCursorForWindow(HWND hwnd, bool grabbing) noexcept;

    /// 进程退出或测试清理时可选释放内部缓存的自定义光标句柄
    static void clearCache() noexcept;
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_UTILS_DRAGCURSORUTILS_H
