#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ContextualShortcutPolicy.h — 功能内上下文快捷键优先仲裁单一事实源 (SSOT)
//
// 职责:
//   1. 定义搜索窗口内快速预览快捷键的权威默认值 ("Alt+P") 及旧默认迁移纯函数；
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
#include <string>
#include <string_view>

namespace tools3000::core {

/// 搜索窗口内「快速预览选中结果」默认上下文快捷键（与前端 DEFAULT_SEARCH_PREVIEW_SHORTCUT 1:1 对齐；
/// 严格避让全局 Toggle Search 默认 Alt+Space 与全局 Pin Paste 默认 F3）
inline constexpr const char* kDefaultSearchPreviewShortcut = "Alt+P";

/// 历史旧默认搜索预览快捷键（v1.6.30 及之前曾为 "Alt+Space"，与默认 Toggle Search 撞车）
inline constexpr const char* kLegacyDefaultSearchPreviewShortcut = "Alt+Space";

namespace detail {

inline constexpr std::string_view trimAsciiWhitespace(std::string_view sv) noexcept {
    while (!sv.empty() && (sv.front() == ' ' || sv.front() == '\t' || sv.front() == '\r' || sv.front() == '\n')) {
        sv.remove_prefix(1);
    }
    while (!sv.empty() && (sv.back() == ' ' || sv.back() == '\t' || sv.back() == '\r' || sv.back() == '\n')) {
        sv.remove_suffix(1);
    }
    return sv;
}

inline constexpr bool asciiEqualsIgnoreCase(std::string_view a, std::string_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        const char ca = (a[i] >= 'A' && a[i] <= 'Z') ? static_cast<char>(a[i] + ('a' - 'A')) : a[i];
        const char cb = (b[i] >= 'A' && b[i] <= 'Z') ? static_cast<char>(b[i] + ('a' - 'A')) : b[i];
        if (ca != cb) return false;
    }
    return true;
}

}  // namespace detail

/// 判断配置的搜索预览快捷键是否应从历史旧默认 "Alt+Space" 自动平滑迁移至新默认 "Alt+P"：
///   - 若用户已显式保存过自定义标记 (`hasExplicitCustomFlag == true`，包含显式清空或显式强绑)，100% 尊重不迁移；
///   - 若未标记自定义，且配置值为旧默认 "Alt+Space"，同时全局 Toggle Search 亦为默认 "Alt+Space"（或未配置为空），
///     自动迁移回落至 "Alt+P"，确保所有升级用户在搜索窗获焦时按 Alt+Space 立即直觉关闭搜索窗。
inline constexpr bool shouldMigrateLegacySearchPreviewShortcut(
    std::string_view configuredShortcut,
    std::string_view toggleSearchShortcut,
    bool hasExplicitCustomFlag) noexcept {
    if (hasExplicitCustomFlag) {
        return false;
    }
    const std::string_view cleanPreview = detail::trimAsciiWhitespace(configuredShortcut);
    if (!detail::asciiEqualsIgnoreCase(cleanPreview, kLegacyDefaultSearchPreviewShortcut)) {
        return false;
    }
    const std::string_view cleanToggle = detail::trimAsciiWhitespace(toggleSearchShortcut);
    return cleanToggle.empty() ||
           detail::asciiEqualsIgnoreCase(cleanToggle, kLegacyDefaultSearchPreviewShortcut);
}

/// 解析实际生效的搜索预览快捷键字符串（去除首尾空白；命中旧默认撞车自动迁移回落至 "Alt+P"）
inline std::string resolveEffectiveSearchPreviewShortcut(
    std::string_view configuredShortcut,
    std::string_view toggleSearchShortcut,
    bool hasExplicitCustomFlag) {
    if (shouldMigrateLegacySearchPreviewShortcut(
            configuredShortcut, toggleSearchShortcut, hasExplicitCustomFlag)) {
        return kDefaultSearchPreviewShortcut;
    }
    return std::string(detail::trimAsciiWhitespace(configuredShortcut));
}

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

/// 判定热键名称是否为剪贴板历史呼出命令（兼容正式注册名 "Toggle Clipboard" 与别名 "Clipboard History"）
inline constexpr bool isClipboardHistoryHotkeyName(std::string_view hotkeyName) noexcept {
    return hotkeyName == "Toggle Clipboard" || hotkeyName == "Clipboard History";
}

/// 截图/贴图覆盖层活跃期间的精细热键放行裁决：
///   - 常规框选/标注非输入态：沿用基础作用域策略（仅保留 recording 作用域）；
///   - 文字标注框活跃输入子模态 (captureTextEditingActive = true)：
///     额外精确放行剪贴板历史快捷键，让用户可在贴图/截图文字框内无缝唤出历史记录并原地插入；
///     其余非录屏全局热键依然保持挂起防误触。
inline constexpr bool shouldSuspendHotkeyDuringCaptureModal(
    std::string_view scope,
    std::string_view hotkeyName,
    bool captureTextEditingActive) noexcept {
    if (!shouldSuspendHotkeyDuringCaptureModal(scope)) {
        return false;
    }
    if (captureTextEditingActive && isClipboardHistoryHotkeyName(hotkeyName)) {
        return false;
    }
    return true;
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
