#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureOverlayFocusPolicy.h — 截图覆盖层前台获焦与 Shell 瞬态窗识别纯策略 (SSOT)
//
// 解决 Issue #370（Windows 11 开始菜单展开时截屏覆盖层无法获焦并被 ZBID_IMMERSIVE_* 压制）：
//   1. 识别 StartMenuExperienceHost / SearchHost / ShellExperienceHost 等 Shell 瞬态高 Band 窗口：
//      - 不将其记录为截屏退出后的 m_prevForegroundHwnd（防退出时误唤回开始菜单）；
//      - 获焦失败且当前前台仍是此类 Shell 瞬态窗时，允许在冻屏完成后触发安全的 WM_CANCELMODE 助推与短周期补偿重试；
//   2. 严格禁止调用 SwitchToThisWindow(hwnd, TRUE)（Win11 Build 26100+ 会唤醒 ForegroundStaging 保护带）；
//   3. 依据物理 Alt 键态选择「左 Alt + 0xE8 掩码脉冲」或「中性 VK_F24 脉冲」，绝不干扰物理修饰键。
// ─────────────────────────────────────────────────────────────────────────────

#include <cstdint>
#include <string_view>

namespace tools3000::capture {

struct CaptureOverlayFocusPolicy {
    static constexpr uint32_t kFocusRetryTimerId = 0x5430u;
    static constexpr uint32_t kFocusRetryIntervalMs = 20u;
    static constexpr int kMaxFocusRetryAttempts = 4;

    // 微软未分配虚拟键 0xE8（与 window_kit 统一，用于阻断左 Alt 脉冲唤醒菜单 AccessKey）
    static constexpr uint16_t kAltSuppressMaskVk = 0xE8u;
    static constexpr uint16_t kLeftAltScanCode = 0x38u;
    static constexpr uintptr_t kInternalKeyboardExtraTag = 0x54334B42u;

    enum class UnlockPulseKind : uint8_t {
        MaskedLeftAlt = 0,
        NeutralF24 = 1,
    };

    static constexpr bool asciiEqualsIgnoreCase(std::wstring_view a, std::wstring_view b) noexcept {
        if (a.size() != b.size()) return false;
        for (size_t i = 0; i < a.size(); ++i) {
            wchar_t ca = a[i];
            wchar_t cb = b[i];
            if (ca >= L'A' && ca <= L'Z') ca = static_cast<wchar_t>(ca - L'A' + L'a');
            if (cb >= L'A' && cb <= L'Z') cb = static_cast<wchar_t>(cb - L'A' + L'a');
            if (ca != cb) return false;
        }
        return true;
    }

    static constexpr bool asciiEqualsIgnoreCase(std::string_view a, std::string_view b) noexcept {
        if (a.size() != b.size()) return false;
        for (size_t i = 0; i < a.size(); ++i) {
            char ca = a[i];
            char cb = b[i];
            if (ca >= 'A' && ca <= 'Z') ca = static_cast<char>(ca - 'A' + 'a');
            if (cb >= 'A' && cb <= 'Z') cb = static_cast<char>(cb - 'A' + 'a');
            if (ca != cb) return false;
        }
        return true;
    }

    static constexpr std::string_view extractExeBasename(std::string_view pathOrName) noexcept {
        const size_t pos = pathOrName.find_last_of("\\/");
        return (pos == std::string_view::npos) ? pathOrName : pathOrName.substr(pos + 1);
    }

    /// 判定目标窗口是否属于 Windows Shell 瞬态沉浸式浮层（开始菜单、任务栏搜索面板、快速设置/通知中心等）。
    /// 此类窗口在 Win11 中运行于高于 ZBID_DESKTOP 的 Immersive Z-Order Band，仅在失焦或收到取消通知时自动收起。
    static constexpr bool isShellTransientOverlayWindow(
        std::wstring_view className,
        std::string_view exeNameOrPath) noexcept {
        const std::string_view base = extractExeBasename(exeNameOrPath);
        const bool isShellHostExe =
            asciiEqualsIgnoreCase(base, "startmenuexperiencehost.exe") ||
            asciiEqualsIgnoreCase(base, "searchhost.exe") ||
            asciiEqualsIgnoreCase(base, "searchapp.exe") ||
            asciiEqualsIgnoreCase(base, "shellexperiencehost.exe") ||
            asciiEqualsIgnoreCase(base, "shellhost.exe");
        if (!isShellHostExe) {
            return false;
        }
        if (className.empty()) {
            return true;
        }
        return asciiEqualsIgnoreCase(className, L"Windows.UI.Core.CoreWindow") ||
               asciiEqualsIgnoreCase(className, L"ApplicationFrameWindow") ||
               asciiEqualsIgnoreCase(className, L"XamlExplorerHostIslandWindow") ||
               asciiEqualsIgnoreCase(className, L"TopLevelWindowForOverflowXamlIsland") ||
               asciiEqualsIgnoreCase(className, L"ControlCenterWindow");
    }

    /// 判断是否允许将某前台窗口记录为截屏退出后的还焦目标（排除 Shell 瞬态菜单）
    static constexpr bool shouldRecordAsPreviousForeground(
        std::wstring_view className,
        std::string_view exeNameOrPath) noexcept {
        return !isShellTransientOverlayWindow(className, exeNameOrPath);
    }

    /// 依据物理 Alt 按压态选择无副作用的前台破锁键击脉冲
    static constexpr UnlockPulseKind selectUnlockPulse(bool physicalAltDown) noexcept {
        return physicalAltDown ? UnlockPulseKind::NeutralF24 : UnlockPulseKind::MaskedLeftAlt;
    }

    /// 判定在冻屏就绪后是否需要通过合成 Escape 主动收起仍压在 ZBID_IMMERSIVE_* 上的开始菜单/搜索面板
    static constexpr bool shouldDismissShellOverlayWithEscape(
        bool allowShellDismissBoost,
        bool foregroundIsShellTransient,
        bool cursorOverShellTransient,
        bool alreadySentDismissEscape) noexcept {
        return allowShellDismissBoost && !alreadySentDismissEscape &&
               (foregroundIsShellTransient || cursorOverShellTransient);
    }

    /// 判定当前是否处于忽略自身合成 Escape 的安全保护窗内（绝不误关截屏覆盖层）
    static constexpr bool shouldSuppressSyntheticEscape(
        uint64_t nowTickMs,
        uint64_t suppressUntilTickMs) noexcept {
        return suppressUntilTickMs != 0 && nowTickMs <= suppressUntilTickMs;
    }

    static constexpr uint64_t kSyntheticEscSuppressWindowMs = 240u;

    /// 判断是否需要继续排程补偿重试定时器
    static constexpr bool shouldScheduleFocusRetry(bool foregroundOwned, int attemptsSoFar) noexcept {
        return !foregroundOwned && attemptsSoFar < kMaxFocusRetryAttempts;
    }

    /// 模态截图覆盖层意外失焦 (WM_ACTIVATE WA_INACTIVE) 时的焦点恢复裁决上下文 (#554)
    struct ModalFocusRecoveryContext {
        bool overlayActive = false;          // 截图覆盖层处于非 Idle 活跃态
        bool modelessPinEdit = false;        // 非模态贴图二次编辑允许点击外部窗口
        bool modalDialogActive = false;      // 颜色选择框 / 另存为等系统模态对话框活跃
        bool bindingPopupEditing = false;    // 截图内快捷键编辑弹窗活跃
        bool textEditingActive = false;      // 文字标注原地输入态（允许临时呼出剪贴板历史插字）
        bool activatedWindowIsOwned = false; // 激活目标为本覆盖层自有子窗/副屏视口/从属弹窗
    };

    /// 判定模态截图收到意外 WA_INACTIVE 时是否应安全启动有界焦点自愈，绝不与合法弹窗或非模态场景抢焦
    static constexpr bool shouldReclaimModalFocusOnDeactivate(
        const ModalFocusRecoveryContext& ctx) noexcept {
        return ctx.overlayActive &&
               !ctx.modelessPinEdit &&
               !ctx.modalDialogActive &&
               !ctx.bindingPopupEditing &&
               !ctx.textEditingActive &&
               !ctx.activatedWindowIsOwned;
    }
};

}  // namespace tools3000::capture
