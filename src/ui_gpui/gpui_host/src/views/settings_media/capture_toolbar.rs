// ─────────────────────────────────────────────────────────────────────────────
// settings_media/capture_toolbar.rs — 截图快捷键录制与校验
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 截图界面内 5 项动作默认快捷键（对齐 src/capture/CaptureShortcutPolicy.h）
pub(super) const DEFAULT_CAPTURE_ACTION_SHORTCUTS: &[(&str, &str, &str, &str)] = &[
    ("shortcutPin", "cap-sc-pin", "屏幕贴图", "Ctrl+T"),
    ("shortcutOcr", "cap-sc-ocr", "提取文字 (OCR)", "Ctrl+O"),
    ("shortcutTranslate", "cap-sc-translate", "原位翻译", "Ctrl+Shift+T"),
    ("shortcutQrCode", "cap-sc-qrcode", "识别二维码", "Ctrl+Q"),
    ("shortcutScrollCapture", "cap-sc-scroll", "滚动长截图", "Ctrl+L"),
];

/// 判断指定内联录键目标是否支持绑定鼠标按键（中键 / 侧键 X1 / 侧键 X2；对齐 C++ CaptureShortcutPolicy.h 5 项截图动作）
pub(in crate::views::settings_view) fn inline_hotkey_allows_mouse_button(target: &str) -> bool {
    target.starts_with("setting:cap-sc-")
}

/// 将处于录制态的鼠标中键/侧键点击按当前修饰键规范化为后端兼容字符串（如 `MouseMiddle` / `MouseX1` / `Ctrl+MouseX2`）
pub(in crate::views::settings_view) fn format_inline_mouse_button_shortcut(
    target: &str,
    button: gpui_kit::MouseButton,
    mods: gpui_kit::Modifiers,
) -> Option<String> {
    if !inline_hotkey_allows_mouse_button(target) {
        return None;
    }
    let btn_token = match button {
        gpui_kit::MouseButton::Middle => "MouseMiddle",
        gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Back) => "MouseX1",
        gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Forward) => "MouseX2",
        _ => return None,
    };
    let mut parts: Vec<&'static str> = Vec::with_capacity(5);
    if mods.control {
        parts.push("Ctrl");
    }
    if mods.alt {
        parts.push("Alt");
    }
    if mods.shift {
        parts.push("Shift");
    }
    if mods.platform {
        parts.push("Win");
    }
    parts.push(btn_token);
    Some(parts.join("+"))
}

/// 判断给定规范化键名在全局模式下是否允许无 Ctrl/Alt/Win 主修饰键（1:1 对齐 C++ HotkeyDef::isSafe()）
pub(in crate::views::settings_view) fn is_safe_solo_global_key_token(key_token: &str) -> bool {
    if key_token
        .strip_prefix('F')
        .and_then(|s| s.parse::<u8>().ok())
        .is_some_and(|n| (1..=24).contains(&n))
    {
        return true;
    }
    matches!(
        key_token,
        "PrintScreen"
            | "Pause"
            | "ScrollLock"
            | "Num*"
            | "Num+"
            | "Num-"
            | "Num/"
            | "Num."
            | "VolumeMute"
            | "VolumeDown"
            | "VolumeUp"
            | "MediaNext"
            | "MediaPrev"
            | "MediaStop"
            | "MediaPlayPause"
    )
}

/// 若截图内 5 项动作快捷键与截图内置默认单键/组合键重叠，返回温和覆盖提示（不阻断，优先响应自定义动作）
pub(in crate::views::settings_view) fn capture_action_builtin_override_hint(
    combo: &str,
) -> Option<(&'static str, &'static str)> {
    match combo.trim().to_ascii_uppercase().as_str() {
        "C" | "K" | "I" => Some(("取色复制", "Color Picker")),
        "T" => Some(("文字标注工具", "Text Tool")),
        "O" => Some(("椭圆标注工具", "Ellipse Tool")),
        "Q" => Some(("箭头标注工具", "Arrow Tool")),
        "N" => Some(("序号标注工具", "Number Tool")),
        "R" => Some(("矩形标注工具", "Rectangle Tool")),
        "B" => Some(("美化外壳开关", "Beauty Shell")),
        "E" => Some(("标注橡皮擦", "Eraser Tool")),
        "M" => Some(("马赛克/模糊", "Mosaic / Blur")),
        "G" => Some(("荧光笔工具", "Highlighter")),
        "W" | "A" | "S" | "D" => Some(("1px 选区微调", "1px Nudge")),
        "ENTER" => Some(("确认完成截图", "Confirm Capture")),
        "SPACE" => Some(("平移选区", "Pan Selection")),
        "CTRL+C" => Some(("复制选区", "Copy Selection")),
        "CTRL+S" => Some(("另存选区", "Save Selection")),
        "CTRL+Z" => Some(("撤销标注", "Undo Markup")),
        "CTRL+A" => Some(("全屏选区", "Select Full Screen")),
        _ => None,
    }
}

/// 生成内联录键完成后的提示 Toast 文案（兼容 Ctrl+Space 接管与截图内置键温和覆盖说明）
pub(in crate::views::settings_view) fn format_inline_recorded_toast(
    target: &str,
    combo: &str,
) -> String {
    if combo.is_empty() {
        return i18n::t_or_str("", "已清空快捷键绑定", "Cleared shortcut binding");
    }
    if combo.eq_ignore_ascii_case("Ctrl+Space") {
        return fmt_bilingual(
            "已录制快捷键：{{combo}}（将由底层钩子接管系统默认中英文切换键）",
            "Recorded shortcut: {{combo}} (system IME toggle overridden by low-level hook)",
            &[("combo", combo)],
        );
    }
    if inline_hotkey_allows_mouse_button(target) {
        if let Some((zh_builtin, en_builtin)) = capture_action_builtin_override_hint(combo) {
            let builtin = i18n::t_or_str("", zh_builtin, en_builtin);
            return fmt_bilingual(
                "已录制快捷键：{{combo}}（截图内将优先触发此动作，覆盖默认「{{builtin}}」）",
                "Recorded shortcut: {{combo}} (prioritized over built-in \"{{builtin}}\" inside capture)",
                &[("combo", combo), ("builtin", builtin.as_str())],
            );
        }
    }
    fmt_bilingual(
        "已录制快捷键：{{combo}}",
        "Recorded shortcut: {{combo}}",
        &[("combo", combo)],
    )
}

impl SettingsAppView {
    /// 捕获截图内 5 项动作快捷键录制态下的鼠标中键与侧键 X1/X2 按下事件（Issue #295 / #302）
    pub(in crate::views::settings_view) fn handle_inline_mouse_shortcut_down(
        &mut self,
        ev: &gpui_kit::MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.hotkey_ui.inline_hotkey_target.clone() else {
            return;
        };
        if let Some(combo) = format_inline_mouse_button_shortcut(&target, ev.button, ev.modifiers) {
            cx.stop_propagation();
            self.finish_inline_hotkey_recording(&target, &combo, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_mouse_shortcuts_capture_middle_and_side_buttons_and_reject_other_targets() {
        let bare = gpui_kit::Modifiers::default();
        assert_eq!(
            format_inline_mouse_button_shortcut("setting:cap-sc-pin", gpui_kit::MouseButton::Middle, bare)
                .as_deref(),
            Some("MouseMiddle")
        );
        assert_eq!(
            format_inline_mouse_button_shortcut(
                "setting:cap-sc-pin",
                gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Back),
                bare
            )
            .as_deref(),
            Some("MouseX1")
        );
        assert_eq!(
            format_inline_mouse_button_shortcut(
                "setting:cap-sc-translate",
                gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Forward),
                bare
            )
            .as_deref(),
            Some("MouseX2")
        );
        let ctrl_shift = gpui_kit::Modifiers {
            control: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(
            format_inline_mouse_button_shortcut(
                "setting:cap-sc-ocr",
                gpui_kit::MouseButton::Middle,
                ctrl_shift
            )
            .as_deref(),
            Some("Ctrl+Shift+MouseMiddle")
        );
        assert_eq!(
            format_inline_mouse_button_shortcut("setting:srch-preview-sc", gpui_kit::MouseButton::Middle, bare),
            None
        );
        assert_eq!(
            format_inline_mouse_button_shortcut("workflow:wf_1", gpui_kit::MouseButton::Middle, bare),
            None
        );
        assert!(is_safe_solo_global_key_token("PrintScreen"));
        assert!(is_safe_solo_global_key_token("Pause"));
        assert!(is_safe_solo_global_key_token("Num+"));
        assert!(is_safe_solo_global_key_token("MediaPlayPause"));
        assert!(!is_safe_solo_global_key_token("A"));
        assert!(capture_action_builtin_override_hint("T").is_some());
        assert!(capture_action_builtin_override_hint("MouseMiddle").is_none());
    }
}
