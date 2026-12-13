#pragma once

#include "core/logger/Logger.h"

#include <windows.h>

#include <exception>
#include <utility>

namespace tools3000::core {

/// RAII 布尔重入标记守卫：保证作用域无论正常返回还是异常退出均可靠复位标记，避免重入锁死。
struct ScopedFlagGuard {
    bool& flag;

    explicit ScopedFlagGuard(bool& target) noexcept : flag(target) {
        flag = true;
    }

    ~ScopedFlagGuard() noexcept {
        flag = false;
    }

    ScopedFlagGuard(const ScopedFlagGuard&) = delete;
    ScopedFlagGuard& operator=(const ScopedFlagGuard&) = delete;
};

/// Win32 WndProc / 子类化回调防异常穿出网关：
/// 在 Windows x64 上，任何未捕获的 C++ 异常一旦穿出 KiUserCallbackDispatcher
/// 会立即触发 STATUS_FATAL_USER_CALLBACK_EXCEPTION (0xC000041D) 强杀整个进程。
/// 本模板在正常路径零开销，仅在异常发生时记录结构化错误日志并安全回退默认值。
template <typename ReturnType, typename Fn>
ReturnType invokeWinCallbackNoThrow(const char* callbackName, ReturnType fallbackValue, Fn&& fn) noexcept {
    try {
        return std::forward<Fn>(fn)();
    } catch (const std::exception& e) {
        LOG_ERROR("Win32 callback exception caught in {}: {}",
                  callbackName ? callbackName : "unknown", e.what());
        return fallbackValue;
    } catch (...) {
        LOG_ERROR("Unknown Win32 callback exception caught in {}",
                  callbackName ? callbackName : "unknown");
        return fallbackValue;
    }
}

/// Win32 WndProc 专用防异常穿出网关：
/// 正常路径零额外调用；仅在捕获 C++ 异常时记录日志并惰性回退 DefWindowProcW。
template <typename Fn>
LRESULT invokeWndProcNoThrow(
    const char* callbackName,
    HWND hwnd,
    UINT msg,
    WPARAM wParam,
    LPARAM lParam,
    Fn&& fn) noexcept {
    try {
        return std::forward<Fn>(fn)();
    } catch (const std::exception& e) {
        LOG_ERROR("Win32 WndProc exception caught in {} (msg=0x{:X}): {}",
                  callbackName ? callbackName : "unknown", msg, e.what());
    } catch (...) {
        LOG_ERROR("Unknown Win32 WndProc exception caught in {} (msg=0x{:X})",
                  callbackName ? callbackName : "unknown", msg);
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

/// 无返回值 Win32 回调（如 WinEventProc / Hook 回调）防异常穿出网关。
template <typename Fn>
void invokeVoidWinCallbackNoThrow(const char* callbackName, Fn&& fn) noexcept {
    try {
        std::forward<Fn>(fn)();
    } catch (const std::exception& e) {
        LOG_ERROR("Win32 void callback exception caught in {}: {}",
                  callbackName ? callbackName : "unknown", e.what());
    } catch (...) {
        LOG_ERROR("Unknown Win32 void callback exception caught in {}",
                  callbackName ? callbackName : "unknown");
    }
}

}  // namespace tools3000::core
