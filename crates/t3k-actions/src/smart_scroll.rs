//! `SmartScrollController` 跨应用三层智能滚顶 / 滚底策略引擎（含 `#189` 浏览器地址栏焦点避让）。

use serde::{Deserialize, Serialize};

use crate::builtin_bus::is_system_desktop_or_shell_class_name;
use crate::constants::{BROWSER_WHEEL_PULSE_DETENT, BROWSER_WHEEL_PULSE_STEPS};

/// 分应用键盘兜底路由策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollTargetStrategy {
    /// Word / WPS / Excel / PDF / 代码编辑器 -> `Ctrl+Home` / `Ctrl+End`
    DocumentCtrlHome,
    /// PowerPoint / WPS 演示 -> `Home` / `End`
    PresentationHome,
    /// 浏览器：PDF 视图或可编辑框用 `Ctrl+Home/End`，普通网页用 `Home/End`（光标在网页区且焦点在地址栏时改走滚轮脉冲）
    BrowserSmart,
    /// 通用桌面列表与音乐播放器 -> `Home` / `End`
    GeneralHome,
}

/// 智能滚顶/滚底三层探针输入快照（支持实机与 100% 离线确定性测试）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartScrollProbe {
    pub exe_name: String,
    pub class_name: String,
    pub window_title: String,
    pub to_top: bool,
    pub prefer_foreground_window: bool,
    pub uia_scroll_succeeded: bool,
    pub win32_vscroll_succeeded: bool,
    pub focus_is_editable_text: bool,
    pub focus_in_browser_chrome: bool,
    pub cursor_over_web_content: bool,
}

/// 三层智能滚动裁决输出动作。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "layer", rename_all = "snake_case")]
pub enum SmartScrollAction {
    BlockedSystemShell,
    UiaScrollPattern,
    Win32NativeVScroll,
    BrowserWheelPulse {
        steps: u32,
        detent: i16,
    },
    KeyCombo {
        use_ctrl: bool,
        virtual_key: &'static str,
        strategy: ScrollTargetStrategy,
    },
}

/// 纯策略分类器：依据小写进程名、窗口类名与标题判定键盘兜底策略。
pub fn classify_scroll_target_strategy(
    exe_lower: &str,
    class_lower: &str,
    title_lower: &str,
) -> ScrollTargetStrategy {
    if matches!(exe_lower, "powerpnt.exe" | "wpp.exe") || class_lower.contains("pptframeclass") {
        return ScrollTargetStrategy::PresentationHome;
    }

    if matches!(
        exe_lower,
        "chrome.exe"
            | "msedge.exe"
            | "firefox.exe"
            | "brave.exe"
            | "vivaldi.exe"
            | "opera.exe"
            | "arc.exe"
            | "waterfox.exe"
            | "floorp.exe"
            | "centbrowser.exe"
            | "360chrome.exe"
            | "360chromex.exe"
            | "qqbrowser.exe"
            | "sogouexplorer.exe"
            | "quark.exe"
            | "zen.exe"
    ) {
        if title_lower.contains(".pdf")
            || title_lower.contains("pdf -")
            || title_lower.contains("pdf \u{2014}")
        {
            return ScrollTargetStrategy::DocumentCtrlHome;
        }
        return ScrollTargetStrategy::BrowserSmart;
    }

    if matches!(
        exe_lower,
        "winword.exe"
            | "wps.exe"
            | "excel.exe"
            | "et.exe"
            | "acrobat.exe"
            | "acrord32.exe"
            | "foxitpdfreader.exe"
            | "foxitreader.exe"
            | "foxitpdfeditor.exe"
            | "sumatrapdf.exe"
            | "pdfxcview.exe"
            | "pdfxedit.exe"
            | "cajvieweru.exe"
            | "okular.exe"
            | "code.exe"
            | "code - insiders.exe"
            | "cursor.exe"
            | "windsurf.exe"
            | "devenv.exe"
            | "idea64.exe"
            | "clion64.exe"
            | "pycharm64.exe"
            | "webstorm64.exe"
            | "goland64.exe"
            | "rider64.exe"
            | "notepad.exe"
            | "notepad++.exe"
            | "sublime_text.exe"
            | "obsidian.exe"
            | "typora.exe"
            | "onenote.exe"
            | "wordpad.exe"
            | "soffice.bin"
    ) || class_lower.contains("opusapp")
        || class_lower.contains("xlmain")
        || class_lower.contains("acrobat")
        || class_lower.contains("scintilla")
    {
        return ScrollTargetStrategy::DocumentCtrlHome;
    }

    ScrollTargetStrategy::GeneralHome
}

/// `#189` 浏览器地址栏/标签栏焦点避让判定：
/// 鼠标手势落在网页渲染区但焦点卡在地址栏时，改走零焦点破坏的高跨度 `WM_MOUSEWHEEL` 脉冲。
pub const fn should_use_browser_wheel_pulse_fallback(
    strategy: ScrollTargetStrategy,
    prefer_foreground_window: bool,
    focus_in_browser_chrome: bool,
    cursor_over_web_content: bool,
) -> bool {
    matches!(strategy, ScrollTargetStrategy::BrowserSmart)
        && !prefer_foreground_window
        && focus_in_browser_chrome
        && cursor_over_web_content
}

/// 三层智能滚动策略控制器。
#[derive(Debug, Default)]
pub struct SmartScrollController;

impl SmartScrollController {
    pub fn new() -> Self {
        Self
    }

    /// 根据三层探针结果裁决最终滚动执行动作（纯函数，100% 确定性可单测）。
    pub fn decide(&self, probe: &SmartScrollProbe) -> SmartScrollAction {
        if is_system_desktop_or_shell_class_name(&probe.class_name) {
            return SmartScrollAction::BlockedSystemShell;
        }
        if probe.uia_scroll_succeeded {
            return SmartScrollAction::UiaScrollPattern;
        }
        if probe.win32_vscroll_succeeded {
            return SmartScrollAction::Win32NativeVScroll;
        }

        let exe_low = probe
            .exe_name
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(&probe.exe_name)
            .to_ascii_lowercase();
        let class_low = probe.class_name.to_ascii_lowercase();
        let title_low = probe.window_title.to_ascii_lowercase();

        let strategy = classify_scroll_target_strategy(&exe_low, &class_low, &title_low);
        if should_use_browser_wheel_pulse_fallback(
            strategy,
            probe.prefer_foreground_window,
            probe.focus_in_browser_chrome,
            probe.cursor_over_web_content,
        ) {
            let detent = if probe.to_top {
                BROWSER_WHEEL_PULSE_DETENT
            } else {
                -BROWSER_WHEEL_PULSE_DETENT
            };
            return SmartScrollAction::BrowserWheelPulse {
                steps: BROWSER_WHEEL_PULSE_STEPS,
                detent,
            };
        }

        let use_ctrl = matches!(strategy, ScrollTargetStrategy::DocumentCtrlHome)
            || (matches!(strategy, ScrollTargetStrategy::BrowserSmart)
                && probe.focus_is_editable_text);
        SmartScrollAction::KeyCombo {
            use_ctrl,
            virtual_key: if probe.to_top { "VK_HOME" } else { "VK_END" },
            strategy,
        }
    }
}
