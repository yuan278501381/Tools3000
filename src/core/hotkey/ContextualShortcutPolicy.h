#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ContextualShortcutPolicy.h — 功能内上下文快捷键优先仲裁单一事实源 (SSOT)
//
// 职责:
//   1. 定义搜索窗口内快速预览快捷键的权威默认值 ("Alt+Space")；
//   2. 提供 64-bit 无锁原子热键编解码，供 1000Hz WH_KEYBOARD_LL 热路径 ~1ns 零锁读取；
//   3. 纯函数裁决搜索/QuickLook 活跃期上下文预览热键的拦截优先级（严格脱离资源管理器
//      g_quickLookEnabled 门控，优先于全局 Toggle Search / Pin Paste 等一切全局热键）；
//   4. 纯函数定义截图模态遮罩活跃期应暂挂的全局热键作用域（保留 recording 作用域控制键）。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_HOTKEY_CONTEXTUALSHORTCUTPOLICY_H
#define TOOLS3000_CORE_HOTKEY_CONTEXTUALSHORTCUTPOLICY_H

#include "core/hotkey/HotkeyManager.h"

#include <cstdint>
#include <string_view>

namespace tools3000::core {

/// 搜索窗口内「快速预览选中结果」默认上下文快捷键（与前端 DEFAULT_SEARCH_PREVIEW_SHORTCUT 1:1 对齐）
inline constexpr const char* kDefaultSearchPreviewShortcut = "Alt+Space";

/// 将单组合热键无损编码为 64-bit 原子整数，供 WH_KEYBOARD_LL 零锁读取（空热键或双击修饰键返回 0）
inline constexpr uint64_t packAtomicHotkey(const HotkeyDef& def) noexcept {
    if (def.doubleTap || def.virtualKey == 0) {
        return 0ULL;
    }
    const uint64_t vkBits = static_cast<uint64_t>(def.virtualKey & 0xFFFFu);
    const uint64_t modBits = static_cast<uint64_t>(static_cast<UINT>(def.modifiers) & 0xFFFFu);
    return 1ULL | (vkBits << 1) | (modBits << 17);
}

/// 从 64-bit 原子整数无损解码为 HotkeyDef（0 表示已清空/未绑定）
inline constexpr HotkeyDef unpackAtomicHotkey(uint64_t packed) noexcept {
    if ((packed & 1ULL) == 0ULL) {
        return HotkeyDef{};
    }
    HotkeyDef def{};
    def.virtualKey = static_cast<UINT>((packed >> 1) & 0xFFFFu);
    def.modifiers = static_cast<ModKey>(static_cast<UINT>((packed >> 17) & 0xFFFFu));
    def.doubleTap = false;
    return def;
}

/// 比较 64-bit 原子热键与当前实时按键 (vkCode, mods) 是否精确匹配
inline constexpr bool matchesPackedHotkey(uint64_t packed, DWORD vkCode, ModKey mods) noexcept {
    if ((packed & 1ULL) == 0ULL) {
        return false;
    }
    const UINT expectedVk = static_cast<UINT>((packed >> 1) & 0xFFFFu);
    const UINT expectedMods = static_cast<UINT>((packed >> 17) & 0xFFFFu);
    return expectedVk != 0 &&
           static_cast<UINT>(vkCode) == expectedVk &&
           static_cast<UINT>(mods) == expectedMods;
}

enum class SearchPreviewKeyDecision : uint8_t {
    PassThrough = 0,
    HideQuickLook = 1,
    TriggerSearchPreview = 2,
};

struct SearchPreviewDecisionContext {
    bool captureOverlayVisible = false;
    bool quickSwitchActive = false;
    bool previewKeyMatches = false;
    bool quickLookVisible = false;
    bool quickLookPinned = false;
    bool quickLookForeground = false;
    bool searchForeground = false;
};

/// 搜索窗口 & QuickLook 活跃期上下文预览热键纯函数裁决（完全独立于资源管理器空格预览开关）：
///   - 截图浮层或 QuickSwitch 切窗活跃时一律放行；
///   - QuickLook 可见且处于有效预览上下文（未置顶，或 QuickLook / 搜索窗本身获焦）时拦截并关闭预览；
///   - 若 QuickLook 已置顶且用户已切至其他第三方软件，放行按键给全局热键（如 Alt+Space 呼出搜索 / F3 贴图）；
///   - 搜索窗前台获焦时拦截并触发选中项预览，绝不被全局 Toggle Search / Pin Paste 等抢走；
///   - 其余前台场景 100% 放行。
inline constexpr SearchPreviewKeyDecision resolveSearchPreviewKeyDecision(
    const SearchPreviewDecisionContext& ctx) noexcept {
    if (ctx.captureOverlayVisible || ctx.quickSwitchActive || !ctx.previewKeyMatches) {
        return SearchPreviewKeyDecision::PassThrough;
    }
    if (ctx.quickLookVisible && (!ctx.quickLookPinned || ctx.quickLookForeground || ctx.searchForeground)) {
        return SearchPreviewKeyDecision::HideQuickLook;
    }
    if (ctx.searchForeground) {
        return SearchPreviewKeyDecision::TriggerSearchPreview;
    }
    return SearchPreviewKeyDecision::PassThrough;
}

/// 截图模态遮罩 (CaptureOverlay) 活跃期间是否应临时物理挂起该作用域的全局热键：
///   - 保留 "recording" 作用域（录屏暂停/抓拍/静音），确保正在录屏时控制键依然响应；
///   - 挂起其余全局/对话框热键，保障用户在截图界面自定义为任意键（如 F3 / Ctrl+Shift+O / Alt+X）
///     均 100% 直达 CaptureOverlay WM_KEYDOWN，绝不被系统 RegisterHotKey 截胡。
inline constexpr bool shouldSuspendHotkeyDuringCaptureModal(std::string_view scope) noexcept {
    return scope != "recording";
}

/// 剪贴板悬浮窗上下文贴图 (Pin Paste) 裁决：
///   - 未置顶且可见（常规呼出浏览态）或置顶且本身处于前台获焦时，按 Pin Paste 直接贴出当前高亮历史图片；
///   - 若剪贴板已图钉置顶在桌面角落、而用户已切去其他软件办公，放行 Pin Paste 给常规桌面/历史贴图，绝不误贴旧图或关掉置顶面板。
inline constexpr bool shouldConsumeContextualPinPaste(
    bool clipboardVisible,
    bool clipboardPinned,
    bool clipboardForeground,
    uint64_t activeSelectedImageId) noexcept {
    if (!clipboardVisible || activeSelectedImageId == 0) {
        return false;
    }
    return !clipboardPinned || clipboardForeground;
}

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_HOTKEY_CONTEXTUALSHORTCUTPOLICY_H
