#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// WinUtilsInternal.h — WinUtils 编译单元私有内部共享辅助
// 仅限 src/core/utils/WinUtils*.cpp 内部包含，严禁对外暴露或导出 DLL 符号。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_UTILS_WINUTILSINTERNAL_H
#define TOOLS3000_CORE_UTILS_WINUTILSINTERNAL_H

#include <windows.h>
#include <objbase.h>
#include <string>
#include <string_view>

namespace tools3000::core::winutils_detail {

/// 进程级 GDI+ 惰性单次初始化守卫（由 WinUtils.cpp 唯一定义，避免跨 TU 重复 GdiplusStartup）
bool ensureGdiplusStarted() noexcept;

/// 栈上 STA COM 作用域守卫（供图标提取与 Shell 启动边界线程复用）
struct ScopedStaComGuard {
    bool needUninit = false;
    ScopedStaComGuard() noexcept {
        const HRESULT hr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        if (hr == S_OK || hr == S_FALSE) {
            needUninit = true;
        }
    }
    ~ScopedStaComGuard() noexcept {
        if (needUninit) {
            CoUninitialize();
        }
    }
    ScopedStaComGuard(const ScopedStaComGuard&) = delete;
    ScopedStaComGuard& operator=(const ScopedStaComGuard&) = delete;
};

/// 路径/进程名归一化（去引号、反斜杠统一、小写、去首尾空白），由 WinUtilsWindowDwm.cpp 定义
std::wstring normalizeForMatch(std::wstring_view raw);

/// 从路径或可执行文件名提取小写基名，由 WinUtilsWindowDwm.cpp 定义
std::wstring extractExeBasenameLower(std::wstring_view exeOrPath);

/// 检测窗口是否处于 DWM Cloaked 状态，由 WinUtilsWindowDwm.cpp 定义
bool isDwmCloakedWindow(HWND hwnd) noexcept;

/// 判断顶层窗口是否为可见、无 owner、非纯工具窗且未 Cloaked 的应用主窗，由 WinUtilsWindowDwm.cpp 定义
bool isEligibleTopLevelAppWindow(HWND hwnd) noexcept;

}  // namespace tools3000::core::winutils_detail

#endif  // TOOLS3000_CORE_UTILS_WINUTILSINTERNAL_H
