// ─────────────────────────────────────────────────────────────────────────────
// hotkey_advisory.rs — 全局快捷键主流应用生态冲突预警与智能安全推荐引擎 (SSOT)
//
// 领域定位：
//   - 常驻全局热键若落在 `Ctrl+Shift+<高频字母>`（如 Ctrl+Shift+R / Ctrl+Shift+O），
//     会被 Windows 内核 RegisterHotKey 无差别截胡（包含物理按下及第三方鼠标手势/宏注入），
//     导致浏览器强制刷新、书签管理、IDE 全局替换/符号跳转、自研看图器旋转等功能异常触发。
//   - 本模块维护 10 组主流高频前台应用黄金热键知识库，并与 C++ `HotkeyPolicy.h`
//     `isMainstreamAppConflictChord` 保持 1:1 对齐；
//   - 仅对非会话期常驻热键发出温和预警（`WhileRecording` 等仅会话生效热键自动豁免），
//     并提供防二次内部碰撞的智能推荐安全键解析器。
// ─────────────────────────────────────────────────────────────────────────────

use crate::catalog::default_capture_hotkey;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MainstreamHotkeyConflict {
    pub canonical_chord: &'static str,
    pub main_key: &'static str,
    pub detail_key: &'static str,
    pub fallback_zh: &'static str,
    pub fallback_en: &'static str,
}

const MAINSTREAM_APP_CONFLICTS: &[MainstreamHotkeyConflict] = &[
    MainstreamHotkeyConflict {
        canonical_chord: "Ctrl+Shift+R",
        main_key: "R",
        detail_key: "hotkeys.advisoryCtrlShiftR",
        fallback_zh: "易与浏览器强制刷新（含第三方鼠标手势「倒V」）、IDE 全局替换及看图器逆时针旋转冲突",
        fallback_en: "Overlaps with browser hard reload (including third-party mouse gestures), IDE replace-in-files, and viewer rotate CCW",
    },
    MainstreamHotkeyConflict {
        canonical_chord: "Ctrl+Shift+O",
        main_key: "O",
        detail_key: "hotkeys.advisoryCtrlShiftO",
        fallback_zh: "易与浏览器书签管理器、VS Code 跳转符号（Go to Symbol）及看图器识图冲突",
        fallback_en: "Overlaps with browser bookmarks manager, VS Code Go to Symbol, and viewer OCR",
    },
    MainstreamHotkeyConflict {
        canonical_chord: "Ctrl+Shift+P",
        main_key: "P",
        detail_key: "hotkeys.advisoryCtrlShiftP",
        fallback_zh: "易与 VS Code / Cursor / 浏览器开发者工具命令面板及系统打印对话框冲突",
        fallback_en: "Overlaps with VS Code / Cursor / DevTools Command Palette and system print dialog",
    },
    MainstreamHotkeyConflict {
        canonical_chord: "Ctrl+Shift+T",
        main_key: "T",
        detail_key: "hotkeys.advisoryCtrlShiftT",
        fallback_zh: "易与主流浏览器「重新打开关闭的标签页」高频快捷键冲突",
        fallback_en: "Overlaps with browser Reopen Closed Tab shortcut",
    },
    MainstreamHotkeyConflict {
        canonical_chord: "Ctrl+Shift+N",
        main_key: "N",
        detail_key: "hotkeys.advisoryCtrlShiftN",
        fallback_zh: "易与浏览器无痕/隐私窗口及资源管理器「新建文件夹」冲突",
        fallback_en: "Overlaps with browser Incognito/Private window and File Explorer New Folder",
    },
    MainstreamHotkeyConflict {
        canonical_chord: "Ctrl+Shift+I",
        main_key: "I",
        detail_key: "hotkeys.advisoryCtrlShiftI",
        fallback_zh: "易与主流浏览器及 Electron 应用开发者工具（DevTools）冲突",
        fallback_en: "Overlaps with browser and Electron Developer Tools (DevTools)",
    },
    MainstreamHotkeyConflict {
        canonical_chord: "Ctrl+Shift+S",
        main_key: "S",
        detail_key: "hotkeys.advisoryCtrlShiftS",
        fallback_zh: "易与浏览器网页捕获及编辑器/设计软件「另存为」冲突",
        fallback_en: "Overlaps with browser web capture and editor/design Save As",
    },
    MainstreamHotkeyConflict {
        canonical_chord: "Ctrl+Shift+F",
        main_key: "F",
        detail_key: "hotkeys.advisoryCtrlShiftF",
        fallback_zh: "易与 VS Code / JetBrains 等编辑器「全局项目搜索」冲突",
        fallback_en: "Overlaps with VS Code / JetBrains global Find in Files",
    },
    MainstreamHotkeyConflict {
        canonical_chord: "Ctrl+Shift+C",
        main_key: "C",
        detail_key: "hotkeys.advisoryCtrlShiftC",
        fallback_zh: "易与浏览器元素审查及终端「复制选中文本」冲突",
        fallback_en: "Overlaps with browser Inspect Element and terminal Copy",
    },
    MainstreamHotkeyConflict {
        canonical_chord: "Ctrl+Shift+V",
        main_key: "V",
        detail_key: "hotkeys.advisoryCtrlShiftV",
        fallback_zh: "易与全系统通用的「粘贴为纯文本」快捷键冲突",
        fallback_en: "Overlaps with the universal Paste as Plain Text shortcut",
    },
];

/// 将任意合法快捷键串规范化为统一无侧别键序（`Ctrl+Alt+Shift+Win+<KEY>`），用于冲突与去重比对。
/// 双击修饰键（`Double+*`）与空串返回原规范形态或 `None`。
pub fn normalize_hotkey_chord_for_advisory(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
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
            "ctrl" | "control" | "lctrl" | "rctrl" => ctrl = true,
            "alt" | "menu" | "lalt" | "ralt" => alt = true,
            "shift" | "lshift" | "rshift" => shift = true,
            "win" | "super" | "meta" | "platform" | "lwin" | "rwin" => win = true,
            other => main_key = other.to_ascii_uppercase(),
        }
    }

    if is_double || main_key.is_empty() {
        return None;
    }

    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if ctrl {
        parts.push("Ctrl");
    }
    if alt {
        parts.push("Alt");
    }
    if shift {
        parts.push("Shift");
    }
    if win {
        parts.push("Win");
    }
    parts.push(&main_key);
    Some(parts.join("+"))
}

/// 判定给定常驻全局快捷键是否与主流高频前台应用快捷键冲突。
/// 仅会话生效（`session_only == true`，如录屏期间才武装的 `Record Pause = Ctrl+Shift+P`）绝不误报。
pub fn detect_mainstream_app_conflict(
    combo: &str,
    session_only: bool,
) -> Option<&'static MainstreamHotkeyConflict> {
    if session_only {
        return None;
    }
    let normalized = normalize_hotkey_chord_for_advisory(combo)?;
    MAINSTREAM_APP_CONFLICTS
        .iter()
        .find(|entry| entry.canonical_chord.eq_ignore_ascii_case(&normalized))
}

fn is_shortcut_occupied(candidate: &str, occupied_shortcuts: &[String]) -> bool {
    let Some(cand_norm) = normalize_hotkey_chord_for_advisory(candidate) else {
        return false;
    };
    occupied_shortcuts.iter().any(|existing| {
        normalize_hotkey_chord_for_advisory(existing)
            .map(|n| n.eq_ignore_ascii_case(&cand_norm))
            .unwrap_or(false)
    })
}

/// 为命中主流应用冲突的快捷键智能挑选零碰撞的推荐安全组合键：
/// 1. 优先采用该功能自身的安全出厂默认键（如 `Record -> Alt+Shift+R`、`OCR -> Alt+Shift+O`）；
/// 2. 否则按同主键安全领地顺序 `Alt+Shift+<K>` -> `Ctrl+Alt+<K>` -> `Ctrl+Alt+Shift+<K>` 探测，
///    自动跳过已被 Tools3000 其他功能占用的快捷键，杜绝一键改键后引发新的内部冲突。
pub fn recommend_safe_hotkey_for_conflict(
    raw_name: &str,
    current_combo: &str,
    occupied_shortcuts: &[String],
) -> Option<String> {
    let conflict = detect_mainstream_app_conflict(current_combo, false)?;
    let cur_norm = normalize_hotkey_chord_for_advisory(current_combo)?;

    if let Some(factory_dft) = default_capture_hotkey(raw_name) {
        if !factory_dft.is_empty()
            && detect_mainstream_app_conflict(factory_dft, false).is_none()
            && normalize_hotkey_chord_for_advisory(factory_dft)
                .map(|n| !n.eq_ignore_ascii_case(&cur_norm))
                .unwrap_or(false)
            && !is_shortcut_occupied(factory_dft, occupied_shortcuts)
        {
            return Some(factory_dft.to_string());
        }
    }

    let key = conflict.main_key;
    let candidates = [
        format!("Alt+Shift+{key}"),
        format!("Ctrl+Alt+{key}"),
        format!("Ctrl+Alt+Shift+{key}"),
    ];
    for cand in candidates {
        if normalize_hotkey_chord_for_advisory(&cand)
            .map(|n| n.eq_ignore_ascii_case(&cur_norm))
            .unwrap_or(false)
        {
            continue;
        }
        if !is_shortcut_occupied(&cand, occupied_shortcuts) {
            return Some(cand);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::CAPTURE_DEFAULT_HOTKEYS;

    #[test]
    fn mainstream_conflict_detection_handles_order_case_sides_and_session_exemption() {
        // 标准与乱序/小写/侧别变体均精准识别
        for variant in [
            "Ctrl+Shift+R",
            "shift+ctrl+r",
            "LCtrl+LShift+R",
            "Ctrl + Shift + O",
            "Ctrl+Shift+P",
            "Ctrl+Shift+T",
            "Ctrl+Shift+N",
            "Ctrl+Shift+I",
            "Ctrl+Shift+S",
            "Ctrl+Shift+F",
            "Ctrl+Shift+C",
            "Ctrl+Shift+V",
        ] {
            assert!(
                detect_mainstream_app_conflict(variant, false).is_some(),
                "expected mainstream conflict advisory for '{variant}'"
            );
        }

        // 仅会话生效（WhileRecording）绝不误报
        assert!(detect_mainstream_app_conflict("Ctrl+Shift+P", true).is_none());
        assert!(detect_mainstream_app_conflict("Ctrl+Shift+S", true).is_none());

        // 安全领地组合键与双击/功能键零误报
        for safe in [
            "",
            "Alt+Shift+R",
            "Alt+Shift+O",
            "Alt+Shift+T",
            "Alt+Shift+D",
            "Ctrl+Alt+R",
            "Ctrl+Alt+D",
            "F1",
            "F3",
            "Alt+Space",
            "Double+Ctrl",
            "Ctrl+Shift+G",
        ] {
            assert!(
                detect_mainstream_app_conflict(safe, false).is_none(),
                "unexpected conflict advisory for safe hotkey '{safe}'"
            );
        }
    }

    #[test]
    fn recommend_safe_hotkey_prefers_safe_default_and_avoids_internal_collisions() {
        assert_eq!(
            recommend_safe_hotkey_for_conflict("Record", "Ctrl+Shift+R", &[]),
            Some("Alt+Shift+R".to_string())
        );
        assert_eq!(
            recommend_safe_hotkey_for_conflict("OCR", "Ctrl+Shift+O", &[]),
            Some("Alt+Shift+O".to_string())
        );

        // 若 Alt+Shift+R 已被其他功能占用，自动跳到 Ctrl+Alt+R 绝不制造新的内部冲突
        let occupied = vec!["Alt+Shift+R".to_string()];
        assert_eq!(
            recommend_safe_hotkey_for_conflict("Record", "Ctrl+Shift+R", &occupied),
            Some("Ctrl+Alt+R".to_string())
        );

        // 若 Alt+Shift+T 已被 Open Translator 占用，为其他误绑 Ctrl+Shift+T 的功能自动避让为 Ctrl+Alt+T
        let occupied_t = vec!["Alt+Shift+T".to_string()];
        assert_eq!(
            recommend_safe_hotkey_for_conflict("Custom Action", "Ctrl+Shift+T", &occupied_t),
            Some("Ctrl+Alt+T".to_string())
        );
    }

    #[test]
    fn all_factory_default_capture_hotkeys_stay_outside_mainstream_conflict_zone() {
        for &(name, shortcut) in CAPTURE_DEFAULT_HOTKEYS {
            assert!(
                detect_mainstream_app_conflict(shortcut, false).is_none(),
                "factory default hotkey '{name}' = '{shortcut}' must not collide with mainstream browser/IDE chords"
            );
        }
    }
}
