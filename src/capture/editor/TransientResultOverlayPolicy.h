#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// TransientResultOverlayPolicy.h — 独立原地无痕结果浮层关闭方式与贴图快捷键纯策略
//
// 职责:
//   1. 与 PinWindow 共享同一配置源（/capture/pinDoubleClickAction、
//      /capture/pinMiddleClickAction、/capture/pinMiddleClickClose），同时保持
//      零 PinWindow 符号依赖与零 OpenCV/D2D 耦合；
//   2. 统一裁决双击、中键、右键点击在译文态 / 原文 OCR 态 / 操作条上的行为，
//      确保当贴图配置为双击关闭或中键关闭时，右键单击不再误关浮层；
//   3. 统一匹配与格式化截图「转为贴图」快捷键（/capture/shortcutPin），支撑
//      离线确定性单元测试与按钮标签/Tooltip 实时联动。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_TRANSIENTRESULTOVERLAYPOLICY_H
#define TOOLS3000_CAPTURE_TRANSIENTRESULTOVERLAYPOLICY_H

#include <windows.h>

#include <cstdint>
#include <string>
#include <string_view>

namespace tools3000::capture {

/// 与 PinWindow 100% 同源的鼠标关闭配置键（单一事实源，零 PinWindow 符号依赖）
namespace TransientCloseConfigKeys {
inline constexpr const char* kPinDoubleClickAction = "/capture/pinDoubleClickAction";
inline constexpr const char* kPinMiddleClickAction = "/capture/pinMiddleClickAction";
inline constexpr const char* kPinMiddleClickClose  = "/capture/pinMiddleClickClose";
inline constexpr const char* kShortcutPin          = "/capture/shortcutPin";
} // namespace TransientCloseConfigKeys

/// 贴图双击动作配置映射（与 PinWindow::DoubleClickAction 同构）
enum class TransientDoubleClickMode : uint8_t {
    Edit  = 0,  // "edit"（默认）：浮层双击 OCR 行复制该行，空白/译文态不误关
    Fold  = 1,  // "fold"：浮层无折叠态，保持与 Edit 一致
    Close = 2,  // "close"：双击图像区域直接关闭，与 PinWindow 100% 一致
};

/// 贴图中键动作配置映射（与 PinWindow::MiddleClickAction 同构）
enum class TransientMiddleClickMode : uint8_t {
    ResetScale = 0,  // "reset_scale"（默认）：恢复 1:1 缩放
    Close      = 1,  // "close"：中键单击直接关闭，与 PinWindow 100% 一致
    Fold       = 2,  // "fold"：浮层无折叠态，保持恢复 1:1 缩放
};

/// 继承自贴图偏好的浮层关闭配置快照
struct TransientCloseConfig {
    TransientDoubleClickMode doubleClickAction = TransientDoubleClickMode::Edit;
    TransientMiddleClickMode middleClickAction = TransientMiddleClickMode::ResetScale;
};

/// 左键双击裁决结果
enum class TransientDoubleClickOutcome : uint8_t {
    None         = 0,
    CopyOcrLine  = 1,
    CloseOverlay = 2,
};

/// 中键单击裁决结果
enum class TransientMiddleClickOutcome : uint8_t {
    None         = 0,
    ResetZoom    = 1,
    CloseOverlay = 2,
};

/// 轻量快捷键绑定值对象（零 OpenCV / 零 ConfigManager 依赖，可从 CaptureActionShortcut 无损转换）
struct TransientShortcutBinding {
    bool ctrl = false;
    bool alt = false;
    bool shift = false;
    bool win = false;
    WPARAM vk = 0;
    std::wstring displayLabel;

    constexpr bool isBound() const noexcept { return vk != 0; }

    constexpr bool isMouseButton() const noexcept {
        return vk == VK_MBUTTON || vk == VK_XBUTTON1 || vk == VK_XBUTTON2;
    }

    constexpr bool matchesKey(WPARAM keyVk, bool isCtrl, bool isShift, bool isAlt, bool isWin = false) const noexcept {
        return vk != 0 &&
               !isMouseButton() &&
               vk == keyVk &&
               ctrl == isCtrl &&
               shift == isShift &&
               alt == isAlt &&
               win == isWin;
    }

    constexpr bool matchesMouseButton(WPARAM buttonVk, bool isCtrl, bool isShift, bool isAlt, bool isWin = false) const noexcept {
        return isMouseButton() &&
               vk == buttonVk &&
               ctrl == isCtrl &&
               shift == isShift &&
               alt == isAlt &&
               win == isWin;
    }
};

class TransientClosePolicy {
public:
    /// 解析 /capture/pinDoubleClickAction 配置值（与 PinWindow::parseDoubleClickAction 100% 同构）
    static constexpr TransientDoubleClickMode parsePinDoubleClickAction(std::string_view value) noexcept {
        if (value == "close") return TransientDoubleClickMode::Close;
        if (value == "fold") return TransientDoubleClickMode::Fold;
        return TransientDoubleClickMode::Edit;
    }

    /// 解析 /capture/pinMiddleClickAction 与历史布尔键 /capture/pinMiddleClickClose
    static constexpr TransientMiddleClickMode parsePinMiddleClickAction(
        std::string_view value,
        bool legacyMiddleClickClose = false) noexcept {
        if (legacyMiddleClickClose) return TransientMiddleClickMode::Close;
        if (value == "close") return TransientMiddleClickMode::Close;
        if (value == "fold") return TransientMiddleClickMode::Fold;
        return TransientMiddleClickMode::ResetScale;
    }

    /// 裁决左键双击行为：
    ///   - 命中操作条区永不关闭，防连点按钮误关；
    ///   - 贴图配置为双击关闭 ("close") 时，译文态与原文 OCR 态双击图像区均直接关闭（对齐 PinWindow 优先级）；
    ///   - 否则在原文 OCR 态双击文字行时保持原有「选中并复制该行」快捷能力。
    static constexpr TransientDoubleClickOutcome resolveDoubleClickOutcome(
        const TransientCloseConfig& cfg,
        bool hitBarArea,
        bool hitImageArea,
        bool isShowingTranslation,
        bool hitOcrLine) noexcept {
        if (hitBarArea || !hitImageArea) {
            return TransientDoubleClickOutcome::None;
        }
        if (cfg.doubleClickAction == TransientDoubleClickMode::Close) {
            return TransientDoubleClickOutcome::CloseOverlay;
        }
        if (!isShowingTranslation && hitOcrLine) {
            return TransientDoubleClickOutcome::CopyOcrLine;
        }
        return TransientDoubleClickOutcome::None;
    }

    /// 判断当前左键双击是否应关闭浮层
    static constexpr bool shouldCloseOnDoubleClick(
        const TransientCloseConfig& cfg,
        bool hitBarArea,
        bool hitImageArea,
        bool isShowingTranslation,
        bool hitOcrLine) noexcept {
        return resolveDoubleClickOutcome(cfg, hitBarArea, hitImageArea, isShowingTranslation, hitOcrLine)
            == TransientDoubleClickOutcome::CloseOverlay;
    }

    /// 裁决鼠标中键单击行为（遵循 /capture/pinMiddleClickAction & /capture/pinMiddleClickClose）
    static constexpr TransientMiddleClickOutcome resolveMiddleClickOutcome(
        const TransientCloseConfig& cfg,
        bool hitBarArea) noexcept {
        if (hitBarArea) {
            return TransientMiddleClickOutcome::None;
        }
        if (cfg.middleClickAction == TransientMiddleClickMode::Close) {
            return TransientMiddleClickOutcome::CloseOverlay;
        }
        return TransientMiddleClickOutcome::ResetZoom;
    }

    /// 判断鼠标右键单击是否应关闭浮层：
    ///   - 命中操作条区永不关闭；
    ///   - 若用户已将贴图显式设为「双击关闭」或「中键关闭」，右键单击不再误关窗口；
    ///   - 若贴图未配置鼠标关闭手势（默认 edit + reset_scale），保留原无痕浮层右键快捷退场。
    static constexpr bool shouldCloseOnRightClick(
        const TransientCloseConfig& cfg,
        bool hitBarArea) noexcept {
        if (hitBarArea) {
            return false;
        }
        if (cfg.doubleClickAction == TransientDoubleClickMode::Close ||
            cfg.middleClickAction == TransientMiddleClickMode::Close) {
            return false;
        }
        return true;
    }

    /// 裁决键盘按键是否命中「转为贴图」快捷键（排除重复连发与裸 Esc，受允许转为贴图能力门控）
    static constexpr bool matchesPromoteToPinKey(
        const TransientShortcutBinding& pinBinding,
        WPARAM resolvedVk,
        bool ctrl,
        bool shift,
        bool alt,
        bool win,
        bool isAutoRepeat,
        bool canPromoteToPin) noexcept {
        if (!canPromoteToPin || isAutoRepeat || resolvedVk == 0 || resolvedVk == VK_ESCAPE) {
            return false;
        }
        return pinBinding.matchesKey(resolvedVk, ctrl, shift, alt, win);
    }

    /// 裁决鼠标按键（如 MouseMiddle / MouseX1 / MouseX2）是否命中「转为贴图」快捷键
    static constexpr bool matchesPromoteToPinMouse(
        const TransientShortcutBinding& pinBinding,
        WPARAM mouseButtonVk,
        bool ctrl,
        bool shift,
        bool alt,
        bool win,
        bool canPromoteToPin) noexcept {
        if (!canPromoteToPin) {
            return false;
        }
        return pinBinding.matchesMouseButton(mouseButtonVk, ctrl, shift, alt, win);
    }

    /// 构造「转为贴图」按钮紧凑标签：短单键（如 T / F3，长度 <= 3）直接内联展示「标签·键帽」，
    /// 较长组合键（如 Ctrl+T / Ctrl+Shift+P）保持按钮精简避免挤压操作条，完整键帽在悬停 Tooltip 展示。
    static std::wstring formatPinButtonLabel(
        std::wstring_view baseLabel,
        std::wstring_view shortcutDisplay) {
        if (shortcutDisplay.empty() || shortcutDisplay.size() > 3) {
            return std::wstring(baseLabel);
        }
        std::wstring out;
        out.reserve(baseLabel.size() + shortcutDisplay.size() + 1);
        out.append(baseLabel);
        out.push_back(L'\u00B7');
        out.append(shortcutDisplay);
        return out;
    }

    /// 构造带实时生效快捷键的按钮悬停 Tooltip（如 "转为贴图 (Ctrl+T)" / "Pin (T)"；解绑时仅显示原名）
    static std::wstring formatButtonTooltipWithShortcut(
        std::wstring_view baseTitle,
        std::wstring_view shortcutDisplay) {
        if (shortcutDisplay.empty()) {
            return std::wstring(baseTitle);
        }
        std::wstring out;
        out.reserve(baseTitle.size() + shortcutDisplay.size() + 3);
        out.append(baseTitle);
        out.append(L" (");
        out.append(shortcutDisplay);
        out.push_back(L')');
        return out;
    }
};

} // namespace tools3000::capture

#endif // TOOLS3000_CAPTURE_TRANSIENTRESULTOVERLAYPOLICY_H
