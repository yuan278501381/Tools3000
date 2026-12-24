// ─────────────────────────────────────────────────────────────────────────────
// settings_hotkey.rs — 设置中心通用快捷键录制规范化与安全分级（单一事实源）
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::KeyDownEvent;

use super::pages_media;

/// 判断键名令牌是否为 Windows 保留/未分配虚键（如 0xE8 / 0xFC / 0xFF）、未识别伪键名或控制字符（Issue #482 SSOT）
pub fn is_reserved_or_invalid_hotkey_token(raw_token: &str) -> bool {
    let token = raw_token.trim();
    if token.is_empty() {
        return true;
    }
    if token.chars().any(|c| c.is_control()) {
        return true;
    }
    let lower = token.to_ascii_lowercase();
    // 前端绝不应生成或提交任意十六进制未知虚键字符串（典型为 0xE8 开始菜单掩码键 / 0xFC VK_NONAME / 0xFF 保留码）
    if lower.starts_with("0x") {
        return true;
    }
    matches!(
        lower.as_str(),
        "unidentified"
            | "unknown"
            | "none"
            | "null"
            | "noname"
            | "vk_noname"
            | "vk_packet"
            | "packet"
            | "dead"
            | "process"
            | "vk_e8"
            | "vk_ff"
            | "vk_fc"
    )
}

/// 校验完整快捷键字符串是否合法且不含保留/未分配虚键（空串表示清空绑定，视为合法）
pub fn is_valid_recorded_hotkey_combo(combo: &str) -> bool {
    let trimmed = combo.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return false;
    }

    let lower_full = trimmed.to_ascii_lowercase();
    if let Some(rest) = lower_full.strip_prefix("double+") {
        let mod_tok = rest.trim();
        return matches!(
            mod_tok,
            "ctrl"
                | "control"
                | "lctrl"
                | "rctrl"
                | "lcontrol"
                | "rcontrol"
                | "leftctrl"
                | "rightctrl"
                | "alt"
                | "lalt"
                | "ralt"
                | "lmenu"
                | "rmenu"
                | "leftalt"
                | "rightalt"
                | "shift"
                | "lshift"
                | "rshift"
                | "leftshift"
                | "rightshift"
        );
    }

    // 按最长前缀剥离修饰键（保留 Ctrl++ / Ctrl+Num+ 等合法主键）
    const MOD_PREFIXES: &[&str] = &[
        "lcontrol",
        "leftctrl",
        "rcontrol",
        "rightctrl",
        "leftshift",
        "rightshift",
        "leftalt",
        "rightalt",
        "leftwin",
        "rightwin",
        "control",
        "platform",
        "lshift",
        "rshift",
        "lctrl",
        "rctrl",
        "lmenu",
        "rmenu",
        "shift",
        "super",
        "lalt",
        "ralt",
        "lwin",
        "rwin",
        "ctrl",
        "meta",
        "alt",
        "win",
    ];

    let mut rest = trimmed;
    let mut had_modifier = false;
    loop {
        let rest_lower = rest.to_ascii_lowercase();
        let mut matched_next: Option<&str> = None;
        for prefix in MOD_PREFIXES {
            if let Some(after_mod) = rest_lower.strip_prefix(prefix) {
                let ws_len = after_mod.len() - after_mod.trim_start().len();
                let after_ws = &after_mod[ws_len..];
                if after_ws.starts_with('+') {
                    let consume_bytes = prefix.len() + ws_len + 1;
                    if consume_bytes <= rest.len() {
                        matched_next = Some(rest[consume_bytes..].trim_start());
                    }
                    break;
                }
            }
        }
        if let Some(next_rest) = matched_next {
            had_modifier = true;
            rest = next_rest;
        } else {
            break;
        }
    }

    let main_key = rest.trim();
    if is_reserved_or_invalid_hotkey_token(main_key) {
        return false;
    }

    let main_lower = main_key.to_ascii_lowercase();
    let is_mod_name = matches!(
        main_lower.as_str(),
        "ctrl"
            | "control"
            | "lctrl"
            | "rctrl"
            | "alt"
            | "lalt"
            | "ralt"
            | "menu"
            | "shift"
            | "lshift"
            | "rshift"
            | "win"
            | "lwin"
            | "rwin"
            | "meta"
            | "super"
            | "platform"
    );
    if is_mod_name {
        // 仅允许动作发送器无修饰单按 "Win"；禁止 "Ctrl+Win" / "Win+Alt" 等无主键组合
        return !had_modifier && matches!(main_lower.as_str(), "win" | "super" | "meta" | "platform");
    }

    true
}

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

/// 快捷键录制单次按键解析结果（单一事实源，杜绝裸单键静默无反应）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordedHotkeyOutcome {
    /// 成功解析为标准快捷键串（高危组合键交由 `classify_global_hotkey_safety` 触发二次确认弹窗）
    Combo(String),
    /// 单独按下修饰键（Ctrl / Alt / Shift / Win / CapsLock）或空键名，静默等待组合或双击修饰键
    IgnoreModifierOnly,
    /// 全局模式下按下无修饰裸普通输入键（如 V / 1 / Space / 标点），拦截并返回规范键名供界面明确提示
    RejectedBareTypingKey(String),
}

/// 将 GPUI KeyDownEvent 解析为结构化录制结果（#475 方案 B 单一事实源）：
/// - `allow_single_key = true`：放行无修饰单键（用于截图内 5 键、触发角单 Win、手势/改键触发键）；
/// - `allow_single_key = false`（全局热键）：
///   - 放行 Ctrl / Alt / Win 组合键与 F1–F24 等安全独立功能键；
///   - 放行纯 `Shift + 字母/数字/空格/标点`（如 `Shift+V` / `Shift+Space`），交由高危二次确认弹窗裁决；
///   - 拦截无任何修饰符的裸普通输入键，并返回 `RejectedBareTypingKey` 供界面展示清晰原因，绝不静默丢弃！
pub fn parse_recorded_hotkey_ex(
    ev: &KeyDownEvent,
    allow_single_key: bool,
) -> RecordedHotkeyOutcome {
    let raw_key = ev.keystroke.key.trim();
    if raw_key.is_empty() || is_reserved_or_invalid_hotkey_token(raw_key) {
        return RecordedHotkeyOutcome::IgnoreModifierOnly;
    }
    let lower = raw_key.to_ascii_lowercase();
    // 单独按下修饰键不直接结束组合键录制（双击修饰键由上层状态机处理）
    if matches!(
        lower.as_str(),
        "control" | "ctrl" | "alt" | "shift" | "super" | "meta" | "win" | "platform" | "capslock"
    ) {
        if allow_single_key && matches!(lower.as_str(), "super" | "meta" | "win" | "platform") {
            return RecordedHotkeyOutcome::Combo("Win".to_string());
        }
        return RecordedHotkeyOutcome::IgnoreModifierOnly;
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
                None => return RecordedHotkeyOutcome::IgnoreModifierOnly,
            }
        }
    };

    let m = ev.keystroke.modifiers;
    let is_safe_solo = pages_media::capture_toolbar::is_safe_solo_global_key_token(&key_token);
    // 非单键模式（全局热键）：
    // - 裸普通输入键（无 Ctrl/Alt/Win/Shift 且非 F1-F24 等安全功能键）拒绝绑定并反馈明确原因；
    // - 纯 Shift + 常规键放行给 classify_global_hotkey_safety 触发高危二次确认弹窗 (#475 方案 B)。
    if !allow_single_key && !m.control && !m.alt && !m.platform && !m.shift && !is_safe_solo {
        return RecordedHotkeyOutcome::RejectedBareTypingKey(key_token);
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
    RecordedHotkeyOutcome::Combo(parts.join("+"))
}

/// 将 GPUI KeyDownEvent 规范化为 C++ HotkeyDef 可解析的标准快捷键串（如 "Ctrl+Shift+A" / "Shift+V" / "F1"）
/// `allow_single_key = true` 时放行无修饰单键（用于截图内 5 键、触发角单 Win、手势/改键触发键）。
#[allow(dead_code)]
pub fn format_recorded_hotkey_ex(ev: &KeyDownEvent, allow_single_key: bool) -> Option<String> {
    match parse_recorded_hotkey_ex(ev, allow_single_key) {
        RecordedHotkeyOutcome::Combo(combo) => Some(combo),
        RecordedHotkeyOutcome::IgnoreModifierOnly
        | RecordedHotkeyOutcome::RejectedBareTypingKey(_) => None,
    }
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
    if !is_valid_recorded_hotkey_combo(trimmed) {
        return HotkeySafetyTier::HardBlocked;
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

    // 3. 无修饰或仅 Shift 修饰的字母/数字/空格/标点/基础编辑键（与 C++ classifyHotkeySafety 镜像一致）
    if !ctrl && !alt && !win {
        let is_plain_typing_key = matches!(
            main_key.as_str(),
            "SPACE" | "ENTER" | "TAB" | "BACKSPACE"
        ) || (main_key.len() == 1
            && main_key
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_graphic()));
        if is_plain_typing_key {
            return HotkeySafetyTier::DangerousCommon;
        }
    }

    HotkeySafetyTier::Safe
}

/// 若快捷键属于「纯 Shift + 常规输入键」（无 Ctrl / Alt / Win），提取标准展示主键名（如 `"V"` / `"Space"` / `"1"`），
/// 用于高危二次确认弹窗展示精准的大写输入冲突说明与替代建议。
pub fn extract_shift_only_typing_key(combo: &str) -> Option<String> {
    if classify_global_hotkey_safety(combo) != HotkeySafetyTier::DangerousCommon {
        return None;
    }
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut win = false;
    let mut is_double = false;
    let mut main_tok: Option<String> = None;

    for raw_tok in combo.trim().split('+') {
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
            _ => main_tok = Some(tok.to_string()),
        }
    }

    if !shift || ctrl || alt || win || is_double {
        return None;
    }
    let key = main_tok?;
    if key.len() == 1 {
        Some(key.to_ascii_uppercase())
    } else {
        Some(key)
    }
}

/// 仅动作发送器（手势/触发角/键盘映射目标输出）与透传白名单录制允许 `allowSystemCombos: true`；
/// 所有全局触发热键录制一律强制 `false`，防止录键时按 Alt+Tab 切窗或按 Win 被底层直接劫持误绑。
pub(super) fn inline_hotkey_allows_system_combos(target: &str) -> bool {
    matches!(target, "gst-hotkey" | "hc-hotkey" | "rm-to" | "rm-pt")
}

/// 判断内联快捷键录制目标是否允许 `Double+Ctrl` / `Double+Alt` / `Double+Shift` 双击修饰键录制：
/// 仅对全局触发热键类内联目标（`!allow_single_key` 且属于 `workflow:*` / `wm-hk:*` / `ql-hk:*` / `setting:*`）开放，
/// 严格排除键盘映射组合键输出目标（`rm-to` / `rm-from`），避免把单次输出组合键误录为双击修饰键。
pub(super) fn inline_hotkey_supports_double_modifier_tap(
    target: &str,
    allow_single_key: bool,
) -> bool {
    if allow_single_key {
        return false;
    }
    target.starts_with("workflow:")
        || target.starts_with("wm-hk:")
        || target.starts_with("ql-hk:")
        || target.starts_with("setting:")
}

/// 双击修饰键窗口时长（毫秒）：与全局热键录制及 C++ HotkeyManager 双击判定保持 450ms 对齐
pub(super) const DOUBLE_MODIFIER_TAP_WINDOW_MS: u64 = 450;

/// 双击修饰键纯函数状态推进：
/// - 450ms 内连续两次相同修饰键：返回 `(Some("Double+<Mod>"), None)`；
/// - 首次按下、切换修饰键或超时：返回 `(None, Some((mod_name, now)))`。
pub(super) fn advance_double_modifier_tap(
    prev: Option<(&'static str, std::time::Instant)>,
    mod_name: &'static str,
    now: std::time::Instant,
) -> (Option<String>, Option<(&'static str, std::time::Instant)>) {
    if let Some((prev_mod, prev_at)) = prev {
        if prev_mod == mod_name
            && now.duration_since(prev_at)
                <= std::time::Duration::from_millis(DOUBLE_MODIFIER_TAP_WINDOW_MS)
        {
            return (Some(format!("Double+{mod_name}")), None);
        }
    }
    (None, Some((mod_name, now)))
}

/// 统一静默录制态 RPC 载荷（SSOT：同时协调键盘热键、原生钩子辅助录键、鼠标手势/拖框/改键与 WindowKit Alt-Drag 静音）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct RecordingPauseState {
    pub paused: bool,
    pub native_capture: bool,
    pub allow_system_combos: bool,
    pub pause_mouse_hooks: bool,
}

impl RecordingPauseState {
    pub(super) fn to_rpc_params(self) -> serde_json::Value {
        serde_json::json!({
            "paused": self.paused,
            "nativeCapture": self.native_capture,
            "allowSystemCombos": self.allow_system_combos,
            "pauseMouseHooks": self.pause_mouse_hooks,
        })
    }
}

/// 根据当前设置窗口激活态与全部录制会话状态推导唯一权威的后端静默录制状态。
/// 铁律：窗口失焦 (`!window_active`) 时无条件返回全 false，彻底防止切窗后全局热键或鼠标手势永久锁死。
pub(super) fn compute_recording_pause_state(
    window_active: bool,
    recording_hotkey: Option<&str>,
    inline_hotkey_target: Option<&str>,
    wf_recording_drag_active: bool,
    wf_editor_drag_zone_active: bool,
) -> RecordingPauseState {
    if !window_active {
        return RecordingPauseState::default();
    }
    if recording_hotkey.is_some() {
        return RecordingPauseState {
            paused: true,
            native_capture: true,
            allow_system_combos: false,
            pause_mouse_hooks: true,
        };
    }
    if let Some(target) = inline_hotkey_target {
        return RecordingPauseState {
            paused: true,
            native_capture: true,
            allow_system_combos: inline_hotkey_allows_system_combos(target),
            pause_mouse_hooks: true,
        };
    }
    if wf_recording_drag_active || wf_editor_drag_zone_active {
        return RecordingPauseState {
            paused: true,
            native_capture: false,
            allow_system_combos: false,
            pause_mouse_hooks: true,
        };
    }
    RecordingPauseState::default()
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

    fn mk_key_ev(key: &str, ctrl: bool, alt: bool, shift: bool, win: bool) -> KeyDownEvent {
        KeyDownEvent {
            keystroke: gpui_kit::Keystroke {
                modifiers: gpui_kit::Modifiers {
                    control: ctrl,
                    alt,
                    shift,
                    platform: win,
                    function: false,
                },
                key: key.to_string(),
                key_char: None,
            },
            is_held: false,
            prefer_character_input: false,
        }
    }

    #[test]
    fn issue_475_plan_b_allows_shift_combos_as_dangerous_common_and_reports_bare_typing_keys() {
        // 1. 纯 Shift + 字母/数字/空格/标点：全局模式下正常录制成功并归类为 DangerousCommon
        for (raw_key, expected_combo, expected_main) in [
            ("v", "Shift+V", "V"),
            ("space", "Shift+Space", "Space"),
            ("1", "Shift+1", "1"),
            (";", "Shift+;", ";"),
        ] {
            let ev = mk_key_ev(raw_key, false, false, true, false);
            assert_eq!(
                parse_recorded_hotkey_ex(&ev, false),
                RecordedHotkeyOutcome::Combo(expected_combo.to_string())
            );
            assert_eq!(
                format_recorded_hotkey_ex(&ev, false).as_deref(),
                Some(expected_combo)
            );
            assert_eq!(
                classify_global_hotkey_safety(expected_combo),
                HotkeySafetyTier::DangerousCommon
            );
            assert_eq!(
                extract_shift_only_typing_key(expected_combo).as_deref(),
                Some(expected_main)
            );
        }

        // 2. 裸单字母/数字/空格/标点：全局模式拦截并返回带键名的明确拒绝态（绝不静默）
        for (raw_key, expected_token) in [
            ("v", "V"),
            ("1", "1"),
            ("space", "Space"),
            (";", ";"),
        ] {
            let ev = mk_key_ev(raw_key, false, false, false, false);
            assert_eq!(
                parse_recorded_hotkey_ex(&ev, false),
                RecordedHotkeyOutcome::RejectedBareTypingKey(expected_token.to_string())
            );
            assert_eq!(format_recorded_hotkey_ex(&ev, false), None);
            // 单键模式（如截图内动作键）照常放行
            assert_eq!(
                parse_recorded_hotkey_ex(&ev, true),
                RecordedHotkeyOutcome::Combo(expected_token.to_string())
            );
        }

        // 3. 单独修饰键静默忽略；安全功能键与多修饰键保持 Safe
        assert_eq!(
            parse_recorded_hotkey_ex(&mk_key_ev("shift", false, false, true, false), false),
            RecordedHotkeyOutcome::IgnoreModifierOnly
        );
        assert_eq!(classify_global_hotkey_safety("Shift+F1"), HotkeySafetyTier::Safe);
        assert_eq!(extract_shift_only_typing_key("Shift+F1"), None);
        assert_eq!(extract_shift_only_typing_key("Ctrl+V"), None);
        assert_eq!(extract_shift_only_typing_key("Ctrl+Shift+V"), None);
    }

    #[test]
    fn issue_482_rejects_reserved_mask_vk_and_accepts_canonical_win_v() {
        // 1. 保留/未分配掩码虚键令牌与组合（尤其是 0xE8 / 0xFC / 0xFF / Unidentified）必须被 100% 拒绝
        for bad_tok in ["0xE8", "0xe8", "0xFF", "0xFC", "0x00", "Unidentified", "Unknown", "VK_NONAME", "Packet", ""] {
            assert!(
                is_reserved_or_invalid_hotkey_token(bad_tok),
                "expected reserved/invalid token to be rejected: {bad_tok}"
            );
        }
        for bad_combo in [
            "Win+0xE8",
            "Win+0xe8",
            "Ctrl+0xFF",
            "Alt+0xFC",
            "Win+Shift+0xE8",
            "0xE8",
            "Win+Unidentified",
            "Win+",
            "Double+0xE8",
            "Ctrl+Win",
        ] {
            assert!(
                !is_valid_recorded_hotkey_combo(bad_combo),
                "expected polluted combo to be rejected: {bad_combo}"
            );
            assert_eq!(
                classify_global_hotkey_safety(bad_combo),
                HotkeySafetyTier::HardBlocked,
                "expected polluted combo to be HardBlocked: {bad_combo}"
            );
        }

        // 2. 前端录制收到 Win+0xE8 / Win+Unidentified 伪键时静默忽略，绝不污染录制结果
        assert_eq!(
            parse_recorded_hotkey_ex(&mk_key_ev("0xE8", false, false, false, true), false),
            RecordedHotkeyOutcome::IgnoreModifierOnly
        );
        assert_eq!(
            parse_recorded_hotkey_ex(&mk_key_ev("0xFF", false, false, false, true), true),
            RecordedHotkeyOutcome::IgnoreModifierOnly
        );
        assert_eq!(
            parse_recorded_hotkey_ex(&mk_key_ev("Unidentified", false, false, false, true), false),
            RecordedHotkeyOutcome::IgnoreModifierOnly
        );

        // 3. 合法 Win+V / Win+S / Win+Shift+S / Ctrl+Num+ / Ctrl++ / Double+Ctrl 均规范解析并校验通过
        let win_v_ev = mk_key_ev("v", false, false, false, true);
        assert_eq!(
            parse_recorded_hotkey_ex(&win_v_ev, false),
            RecordedHotkeyOutcome::Combo("Win+V".to_string())
        );
        for good_combo in [
            "",
            "Win+V",
            "Win+S",
            "Win+Shift+S",
            "Ctrl+Shift+A",
            "Ctrl+Num+",
            "Ctrl++",
            "Num+",
            "Double+Ctrl",
            "Win",
            "F1",
            "F24",
            "PrintScreen",
        ] {
            assert!(
                is_valid_recorded_hotkey_combo(good_combo),
                "expected valid combo to be accepted: {good_combo}"
            );
        }
        assert_eq!(classify_global_hotkey_safety("Win+V"), HotkeySafetyTier::Safe);
    }

    #[test]
    fn inline_global_targets_support_double_modifier_taps_and_reject_non_global_targets() {
        // 1. 动作流、窗口管理、QuickLook 与全局 setting 热键 (!allow_single_key) 支持 Double+Ctrl/Alt/Shift
        for target in [
            "workflow:preset.zh_convert_replace",
            "workflow:custom_1",
            "wm-hk:sameAppHotkey",
            "wm-hk:openWorkspaceHub",
            "ql-hk:toggle",
            "setting:rem-shortcut",
        ] {
            assert!(
                inline_hotkey_supports_double_modifier_tap(target, false),
                "expected double-modifier support for global target {target}"
            );
            assert!(
                !inline_hotkey_supports_double_modifier_tap(target, true),
                "single-key mode must not hijack solo modifiers for {target}"
            );
        }

        // 2. 改键输入/输出组合键与截图单键动作目标不启用双击修饰键
        for target in ["rm-to", "rm-from", "rm-pt", "gst-hotkey", "hc-hotkey", "mr-combo"] {
            assert!(
                !inline_hotkey_supports_double_modifier_tap(target, false),
                "non-global target {target} must not emit Double+<Mod>"
            );
            assert!(!inline_hotkey_supports_double_modifier_tap(target, true));
        }

        // 3. 双击状态机：450ms 内连按两次相同修饰键触发 Double+Ctrl/Alt/Shift，切换键或超时不误触发
        let t0 = std::time::Instant::now();
        for (raw_key, expected_mod, expected_combo) in [
            ("control", "Ctrl", "Double+Ctrl"),
            ("alt", "Alt", "Double+Alt"),
            ("shift", "Shift", "Double+Shift"),
        ] {
            let ev = mk_key_ev(raw_key, false, false, false, false);
            assert_eq!(detect_solo_modifier(&ev), Some(expected_mod));

            let (first_combo, pending) = advance_double_modifier_tap(None, expected_mod, t0);
            assert_eq!(first_combo, None);
            assert_eq!(pending.map(|(m, _)| m), Some(expected_mod));

            let (second_combo, cleared) = advance_double_modifier_tap(
                pending,
                expected_mod,
                t0 + std::time::Duration::from_millis(220),
            );
            assert_eq!(second_combo.as_deref(), Some(expected_combo));
            assert!(cleared.is_none());
            assert!(is_valid_recorded_hotkey_combo(expected_combo));
            assert_eq!(classify_global_hotkey_safety(expected_combo), HotkeySafetyTier::Safe);
        }

        // 超时 (>450ms) 或切换不同修饰键不会误触发双击
        let (_, pending_ctrl) = advance_double_modifier_tap(None, "Ctrl", t0);
        let (switched, pending_alt) = advance_double_modifier_tap(
            pending_ctrl,
            "Alt",
            t0 + std::time::Duration::from_millis(120),
        );
        assert_eq!(switched, None);
        assert_eq!(pending_alt.map(|(m, _)| m), Some("Alt"));

        let (expired, pending_again) = advance_double_modifier_tap(
            pending_alt,
            "Alt",
            t0 + std::time::Duration::from_millis(700),
        );
        assert_eq!(expired, None);
        assert_eq!(pending_again.map(|(m, _)| m), Some("Alt"));
    }

    #[test]
    fn recording_pause_state_coordinates_mouse_hooks_and_always_releases_on_blur_or_cancel() {
        // 1. 空闲态全关
        let idle = compute_recording_pause_state(true, None, None, false, false);
        assert_eq!(idle, RecordingPauseState::default());
        assert_eq!(
            idle.to_rpc_params(),
            serde_json::json!({
                "paused": false,
                "nativeCapture": false,
                "allowSystemCombos": false,
                "pauseMouseHooks": false,
            })
        );

        // 2. 全局热键录制：暂停热键 + 开启原生捕获 + 同步静默鼠标钩子
        let global_hk = compute_recording_pause_state(true, Some("Super Panel"), None, false, false);
        assert!(global_hk.paused);
        assert!(global_hk.native_capture);
        assert!(!global_hk.allow_system_combos);
        assert!(global_hk.pause_mouse_hooks);

        // 3. 动作流内联热键录制：同步静默鼠标钩子（防止 Alt+右键 被手势截胡），且不允许劫持系统组合键
        let wf_hk = compute_recording_pause_state(
            true,
            None,
            Some("workflow:preset.zh_convert_replace"),
            false,
            false,
        );
        assert!(wf_hk.paused);
        assert!(wf_hk.native_capture);
        assert!(!wf_hk.allow_system_combos);
        assert!(wf_hk.pause_mouse_hooks);

        // 动作发送器内联录键：保留 allowSystemCombos=true 且同样静默鼠标钩子
        let gst_hk = compute_recording_pause_state(true, None, Some("gst-hotkey"), false, false);
        assert!(gst_hk.allow_system_combos);
        assert!(gst_hk.pause_mouse_hooks);

        // 4. 动作流卡片拖框录制 / 编辑器拖框感应区激活：静默热键与鼠标钩子，不开启键盘 nativeCapture
        let card_drag = compute_recording_pause_state(true, None, None, true, false);
        assert_eq!(
            card_drag,
            RecordingPauseState {
                paused: true,
                native_capture: false,
                allow_system_combos: false,
                pause_mouse_hooks: true,
            }
        );
        let editor_drag = compute_recording_pause_state(true, None, None, false, true);
        assert_eq!(editor_drag, card_drag);

        // 5. 窗口失焦：无论任何录制态活跃，无条件释放为全 false 防止锁死系统输入
        assert_eq!(
            compute_recording_pause_state(false, Some("Super Panel"), None, true, true),
            RecordingPauseState::default()
        );
        assert_eq!(
            compute_recording_pause_state(false, None, Some("workflow:x"), true, true),
            RecordingPauseState::default()
        );
    }
}
