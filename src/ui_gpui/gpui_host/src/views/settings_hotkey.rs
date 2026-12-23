// ─────────────────────────────────────────────────────────────────────────────
// settings_hotkey.rs — 设置中心通用快捷键录制规范化与安全分级（单一事实源）
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::KeyDownEvent;

use super::pages_media;

/// 识别单独按下的修饰键标准名（用于 Double+Ctrl / Double+Alt / Double+Shift 双击修饰键录制）
pub fn detect_solo_modifier(ev: &KeyDownEvent) -> Option<&'static str> {
    let lower = ev.keystroke.key.trim().to_ascii_lowercase();
    let m = ev.keystroke.modifiers;
    match lower.as_str() {
        "control" | "ctrl" if !m.alt && !m.shift && !m.platform => Some("Ctrl"),
        "alt" if !m.control && !m.shift && !m.platform => Some("Alt"),
        "shift" if !m.control && !m.alt && !m.platform => Some("Shift"),
        _ => None,
    }
}

/// 解析 F1–F24 / Fn1–Fn24 功能键编号（原生支持罗技 Options+ / G HUB / 雷蛇 / QMK / VIA 扩展功能键）
#[inline]
fn parse_function_key_number(lower: &str) -> Option<u8> {
    lower
        .strip_prefix("fn")
        .or_else(|| lower.strip_prefix('f'))
        .and_then(|digits| digits.parse::<u8>().ok())
        .filter(|n| (1..=24).contains(n))
}

/// 将 GPUI KeyDownEvent 规范化为 C++ HotkeyDef 可解析的标准快捷键串（如 "Ctrl+Shift+A" / "F1" / "F13"）
/// `allow_single_key = true` 时放行无修饰单键（用于截图内 5 键、触发角单 Win、手势/改键触发键）。
pub fn format_recorded_hotkey_ex(ev: &KeyDownEvent, allow_single_key: bool) -> Option<String> {
    let raw_key = ev.keystroke.key.trim();
    if raw_key.is_empty() {
        return None;
    }
    let lower = raw_key.to_ascii_lowercase();
    // 单独按下修饰键不直接结束组合键录制（双击修饰键由上层状态机处理）
    if matches!(
        lower.as_str(),
        "control" | "ctrl" | "alt" | "shift" | "super" | "meta" | "win" | "platform" | "capslock"
    ) {
        if allow_single_key && matches!(lower.as_str(), "super" | "meta" | "win" | "platform") {
            return Some("Win".to_string());
        }
        return None;
    }
    let key_token = match lower.as_str() {
        "space" | " " => "Space".to_string(),
        "enter" | "return" => "Enter".to_string(),
        "tab" => "Tab".to_string(),
        "backspace" => "Backspace".to_string(),
        "delete" => "Delete".to_string(),
        "insert" => "Insert".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        "pageup" => "PageUp".to_string(),
        "pagedown" => "PageDown".to_string(),
        "up" => "Up".to_string(),
        "down" => "Down".to_string(),
        "left" => "Left".to_string(),
        "right" => "Right".to_string(),
        "`" | "backquote" => "`".to_string(),
        "printscreen" | "prtsc" | "snapshot" => "PrintScreen".to_string(),
        "pause" => "Pause".to_string(),
        "scrolllock" => "ScrollLock".to_string(),
        "numpadadd" | "num+" => "Num+".to_string(),
        "numpadsubtract" | "num-" => "Num-".to_string(),
        "numpadmultiply" | "num*" => "Num*".to_string(),
        "numpaddivide" | "num/" => "Num/".to_string(),
        "numpaddecimal" | "num." => "Num.".to_string(),
        other
            if other.starts_with("numpad")
                && other.len() == 7
                && other.as_bytes()[6].is_ascii_digit() =>
        {
            format!("Num{}", other.as_bytes()[6] as char)
        }
        "volumemute" | "audiovolumemute" => "VolumeMute".to_string(),
        "volumedown" | "audiovolumedown" => "VolumeDown".to_string(),
        "volumeup" | "audiovolumeup" => "VolumeUp".to_string(),
        "medianext" | "mediatracknext" => "MediaNext".to_string(),
        "mediaprev" | "mediatrackprevious" => "MediaPrev".to_string(),
        "mediastop" => "MediaStop".to_string(),
        "mediaplaypause" => "MediaPlayPause".to_string(),
        other if parse_function_key_number(other).is_some() => {
            format!("F{}", parse_function_key_number(other).unwrap_or(1))
        }
        other if other.len() == 1 => other.to_ascii_uppercase(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => return None,
            }
        }
    };

    let m = ev.keystroke.modifiers;
    let is_safe_solo = pages_media::capture_toolbar::is_safe_solo_global_key_token(&key_token);
    // 非单键模式（全局热键）：与 C++ HotkeyDef::isSafe() 1:1 对齐，放行 Ctrl/Alt/Win 组合与安全独立功能键
    if !allow_single_key && !m.control && !m.alt && !m.platform && !is_safe_solo {
        return None;
    }

    let mut parts: Vec<&str> = Vec::new();
    if m.control {
        parts.push("Ctrl");
    }
    if m.alt {
        parts.push("Alt");
    }
    if m.shift {
        parts.push("Shift");
    }
    if m.platform {
        parts.push("Win");
    }
    parts.push(&key_token);
    Some(parts.join("+"))
}

/// 全局热键安全分级（1:1 对齐 C++ 后端安全策略）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeySafetyTier {
    /// 常规安全组合键，可直接绑定
    Safe,
    /// 高频系统/编辑器通用单 Ctrl 组合键（如 Ctrl+C / Ctrl+F / Ctrl+Tab），需弹窗二次确认
    DangerousCommon,
    /// 系统核心保留键（Win+L / Ctrl+Alt+Delete / Alt+Tab / Ctrl+Shift+Esc / Alt+F4），绝对禁止绑定
    HardBlocked,
}

/// 判定给定全局快捷键组合的安全分级（与 C++ 后端 1:1 对齐）
pub fn classify_global_hotkey_safety(combo: &str) -> HotkeySafetyTier {
    let trimmed = combo.trim();
    if trimmed.is_empty() {
        return HotkeySafetyTier::Safe;
    }
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut win = false;
    let mut is_double = false;
    let mut main_key = String::new();

    for raw_tok in trimmed.split('+') {
        let tok = raw_tok.trim();
        if tok.is_empty() {
            continue;
        }
        match tok.to_ascii_lowercase().as_str() {
            "double" => is_double = true,
            "ctrl" | "control" => ctrl = true,
            "alt" | "menu" => alt = true,
            "shift" => shift = true,
            "win" | "super" | "meta" | "platform" => win = true,
            "del" | "delete" => main_key = "DELETE".to_string(),
            "esc" | "escape" => main_key = "ESC".to_string(),
            "ret" | "return" | "enter" => main_key = "ENTER".to_string(),
            "back" | "backspace" => main_key = "BACKSPACE".to_string(),
            "tab" => main_key = "TAB".to_string(),
            other => main_key = other.to_ascii_uppercase(),
        }
    }

    if is_double || main_key.is_empty() {
        return HotkeySafetyTier::Safe;
    }

    // 1. 绝对禁止的系统核心保留组合键（1:1 对齐 C++ HotkeyPolicy::classifyHotkeySafety）
    let is_win_l = win && !ctrl && !alt && !shift && main_key == "L";
    let is_ctrl_alt_del = ctrl && alt && !win && main_key == "DELETE";
    let is_alt_tab = alt && !ctrl && !shift && !win && main_key == "TAB";
    let is_ctrl_shift_esc = ctrl && shift && !alt && !win && main_key == "ESC";
    let is_alt_f4 = alt && !ctrl && !shift && !win && main_key == "F4";
    if is_win_l || is_ctrl_alt_del || is_alt_tab || is_ctrl_shift_esc || is_alt_f4 {
        return HotkeySafetyTier::HardBlocked;
    }

    // 2. 单 Ctrl + 高频编辑键（设为全局热键将全局劫持复制/粘贴/查找/保存/撤销等基础操作）
    if ctrl && !alt && !shift && !win {
        let dangerous_key = matches!(
            main_key.as_str(),
            "A" | "C"
                | "F"
                | "N"
                | "P"
                | "R"
                | "S"
                | "T"
                | "V"
                | "W"
                | "X"
                | "Y"
                | "Z"
                | "TAB"
                | "ENTER"
                | "BACKSPACE"
        );
        if dangerous_key {
            return HotkeySafetyTier::DangerousCommon;
        }
    }

    // 3. 无修饰或仅 Shift 修饰的字母/数字/空格（与 C++ classifyHotkeySafety 镜像一致）
    if !ctrl && !alt && !win {
        let is_plain_typing_key = main_key == "SPACE"
            || (main_key.len() == 1
                && main_key
                    .as_bytes()
                    .first()
                    .is_some_and(|b| b.is_ascii_alphanumeric()));
        if is_plain_typing_key {
            return HotkeySafetyTier::DangerousCommon;
        }
    }

    HotkeySafetyTier::Safe
}

/// 仅动作发送器（手势/触发角/键盘映射目标输出）与透传白名单录制允许 `allowSystemCombos: true`；
/// 所有全局触发热键录制一律强制 `false`，防止录键时按 Alt+Tab 切窗或按 Win 被底层直接劫持误绑。
pub(super) fn inline_hotkey_allows_system_combos(target: &str) -> bool {
    matches!(target, "gst-hotkey" | "hc-hotkey" | "rm-to" | "rm-pt")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_function_key_number_covers_full_f1_to_f24_and_rejects_out_of_range() {
        for n in 1..=24u8 {
            assert_eq!(parse_function_key_number(&format!("f{n}")), Some(n));
            assert_eq!(parse_function_key_number(&format!("fn{n}")), Some(n));
        }
        assert_eq!(parse_function_key_number("f0"), None);
        assert_eq!(parse_function_key_number("f25"), None);
        assert_eq!(parse_function_key_number("fn99"), None);
        assert_eq!(parse_function_key_number("fx"), None);
    }
}
