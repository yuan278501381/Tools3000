#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HungHostRecoveryPolicy.h — GPUI 独立宿主假死探活自愈纯策略与 Win32 非阻塞快检 (SSOT)
//
// 核心职责 (Issue #326 补强 A):
//   1. 区分交互式窗口显隐指令 (show / toggle / focusSearch)，常态非显隐命令 0 开销；
//   2. 维护建连启动宽限期 (3000ms) 与自愈冷却节流 (15000ms)，防止冷启误杀或抖动重启风暴；
//   3. 两阶段零阻塞假死实锤探活：
//      - 阶段 1：0ms 纯内核态 `IsHungAppWindow(hwnd)` 快检，健康窗口 0 跨进程消息、0ms 开销；
//      - 阶段 2：仅在阶段 1 返回 TRUE 时，追加 `SendMessageTimeoutW(WM_NULL, SMTO_ABORTIFHUNG | SMTO_BLOCK, 150ms)`
//        二次实锤，彻底杜绝 Windows Ghost Window "应用程序没有响应"。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_HUNGHOSTRECOVERYPOLICY_H
#define TOOLS3000_UI_HUNGHOSTRECOVERYPOLICY_H

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <windows.h>

#include <cstdint>
#include <cstring>
#include <string_view>

namespace tools3000::ui {

inline constexpr uint64_t kStartupGraceMs = 3000u;
inline constexpr uint64_t kRecoveryCooldownMs = 15000u;
inline constexpr DWORD kProbeTimeoutMs = 150u;

/// 仅对交互式窗口显隐指令执行假死探活与前台激活移交（单一事实源）
constexpr bool isInteractiveWindowRevealCommand(std::string_view method) noexcept {
    return method == "show" || method == "toggle" || method == "focusSearch";
}

/// 纯策略状态机（零 Win32 句柄依赖，支持确定性离线单元测试）
class HungHostRecoveryPolicy {
public:
    constexpr explicit HungHostRecoveryPolicy(
        uint64_t startupGraceMs = kStartupGraceMs,
        uint64_t recoveryCooldownMs = kRecoveryCooldownMs) noexcept
        : m_startupGraceMs(startupGraceMs),
          m_recoveryCooldownMs(recoveryCooldownMs) {}

    /// 判定当前是否满足探活条件：已连接、记录了有效建连时刻且已度过启动宽限期
    constexpr bool canProbeNow(
        bool connected,
        uint64_t connectedSinceTickMs,
        uint64_t nowMs) const noexcept {
        if (!connected || connectedSinceTickMs == 0u || nowMs < connectedSinceTickMs) {
            return false;
        }
        return (nowMs - connectedSinceTickMs) >= m_startupGraceMs;
    }

    /// 判定当前是否通过冷却节流（默认 15 秒最多自愈 1 次）
    constexpr bool shouldAttemptRecovery(uint64_t nowMs) const noexcept {
        if (!m_hasRecoveredOnce) {
            return true;
        }
        if (nowMs < m_lastRecoveryTickMs) {
            return false;
        }
        return (nowMs - m_lastRecoveryTickMs) >= m_recoveryCooldownMs;
    }

    /// 记录一次已触发的假死回收自愈时刻
    constexpr void recordRecoveryAttempt(uint64_t nowMs) noexcept {
        m_lastRecoveryTickMs = nowMs;
        m_hasRecoveredOnce = true;
    }

    /// 复位冷却状态（仅在宿主客户端彻底 shutdown 停机时调用；自愈回收期间禁止复位）
    constexpr void reset() noexcept {
        m_lastRecoveryTickMs = 0u;
        m_hasRecoveredOnce = false;
    }

    constexpr uint64_t startupGraceMs() const noexcept { return m_startupGraceMs; }
    constexpr uint64_t recoveryCooldownMs() const noexcept { return m_recoveryCooldownMs; }
    constexpr bool hasRecoveredOnce() const noexcept { return m_hasRecoveredOnce; }
    constexpr uint64_t lastRecoveryTickMs() const noexcept { return m_lastRecoveryTickMs; }

private:
    uint64_t m_startupGraceMs = kStartupGraceMs;
    uint64_t m_recoveryCooldownMs = kRecoveryCooldownMs;
    uint64_t m_lastRecoveryTickMs = 0u;
    bool m_hasRecoveredOnce = false;
};

namespace detail {

inline bool isSystemAuxiliaryWindowClass(HWND hwnd) noexcept {
    wchar_t className[64] = {};
    const int len = GetClassNameW(hwnd, className, static_cast<int>(sizeof(className) / sizeof(className[0])));
    if (len <= 0) {
        return false;
    }
    return std::wcscmp(className, L"IME") == 0 ||
           std::wcscmp(className, L"MSCTFIME UI") == 0 ||
           std::wcscmp(className, L"Default IME") == 0 ||
           std::wcscmp(className, L"CiceroUIWndFrame") == 0;
}

struct HungWindowProbeContext {
    DWORD targetPid = 0;
    DWORD probeTimeoutMs = kProbeTimeoutMs;
    bool foundHung = false;
};

inline BOOL CALLBACK enumHungTopWindowProc(HWND hwnd, LPARAM lParam) noexcept {
    auto* ctx = reinterpret_cast<HungWindowProbeContext*>(lParam);
    if (!ctx || ctx->foundHung) {
        return FALSE;
    }

    DWORD wndPid = 0;
    (void)GetWindowThreadProcessId(hwnd, &wndPid);
    if (wndPid != ctx->targetPid) {
        return TRUE;
    }

    // 跳过子窗、被拥有的辅助弹窗及系统自动挂载的 IME 隐形窗，仅检查该进程顶层可见/隐藏主窗口
    if (GetParent(hwnd) != nullptr) {
        return TRUE;
    }
    const LONG_PTR style = GetWindowLongPtrW(hwnd, GWL_STYLE);
    if ((style & WS_CHILD) != 0) {
        return TRUE;
    }
    if (GetWindow(hwnd, GW_OWNER) != nullptr) {
        return TRUE;
    }
    if (isSystemAuxiliaryWindowClass(hwnd)) {
        return TRUE;
    }
    if (!IsWindow(hwnd)) {
        return TRUE;
    }

    // 阶段 1：0ms 纯内核态快检；常态健康窗口直接返回 FALSE，零阻塞、零消息发送
    if (!IsHungAppWindow(hwnd)) {
        return TRUE;
    }

    // 阶段 2：二次实锤（最多阻塞 probeTimeoutMs），避免刚恢复响应或正在销毁的窗口被误杀
    DWORD_PTR probeResult = 0;
    SetLastError(ERROR_SUCCESS);
    const LRESULT responded = SendMessageTimeoutW(
        hwnd,
        WM_NULL,
        0,
        0,
        SMTO_ABORTIFHUNG | SMTO_BLOCK,
        ctx->probeTimeoutMs,
        &probeResult);
    if (responded == 0) {
        const DWORD err = GetLastError();
        if ((err == ERROR_TIMEOUT || err == ERROR_SUCCESS) && IsWindow(hwnd)) {
            ctx->foundHung = true;
            return FALSE;
        }
    }
    return TRUE;
}

}  // namespace detail

/// 探测指定 PID 的顶层主窗口（含热复用隐藏主窗口）是否实锤假死。
/// 常态健康进程仅做 0ms `IsHungAppWindow` 快检，绝不卡主线程。
inline bool probeProcessHasHungTopWindow(DWORD pid, DWORD probeTimeoutMs = kProbeTimeoutMs) noexcept {
    if (pid == 0) {
        return false;
    }
    detail::HungWindowProbeContext ctx{};
    ctx.targetPid = pid;
    ctx.probeTimeoutMs = (probeTimeoutMs > 0u) ? probeTimeoutMs : kProbeTimeoutMs;
    (void)EnumWindows(&detail::enumHungTopWindowProc, reinterpret_cast<LPARAM>(&ctx));
    return ctx.foundHung;
}

}  // namespace tools3000::ui

#endif  // TOOLS3000_UI_HUNGHOSTRECOVERYPOLICY_H
